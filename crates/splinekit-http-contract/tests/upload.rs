//! An upload binding: one argument's bytes are the whole body; the rest are
//! path and query arguments.

use splinekit_contract::{ContractBuilder as NeutralBuilder, OperationKind};
use splinekit_http_contract::{
    accepted, media_range, ContractBuilder, Error, HttpBinding, HttpMethod, UploadBinding,
};
use splinekit_schema::{Context, Field, Object, Schema, Shape, TypeInfo, UnknownFields};

struct Failure;
impl Schema for Failure {
    fn info() -> TypeInfo {
        TypeInfo::named("test.Failure")
    }
    fn describe(_: &mut Context<'_>) -> splinekit_schema::Result<Shape> {
        Ok(Shape::Object(Object {
            fields: vec![Field::required("code", Shape::Literal("failed".into()))],
            unknown_fields: UnknownFields::Reject,
        }))
    }
}

/// The JSON arguments of an upload operation: the file itself isn't one.
struct Input;
impl Schema for Input {
    fn info() -> TypeInfo {
        TypeInfo::named("test.Upload")
    }
    fn describe(_: &mut Context<'_>) -> splinekit_schema::Result<Shape> {
        Ok(Shape::Object(Object {
            fields: vec![
                Field::required("folder", Shape::String),
                Field::required("name", Shape::String),
            ],
            unknown_fields: UnknownFields::Reject,
        }))
    }
}

fn builder() -> ContractBuilder {
    let mut builder = NeutralBuilder::new("test", "").unwrap();
    builder
        .operation::<Input, String, Failure>("put", "put", OperationKind::Mutation, "")
        .unwrap();
    ContractBuilder::new(builder.finish().unwrap())
}

fn upload(accept: &[&str]) -> HttpBinding {
    HttpBinding {
        method: HttpMethod::Put,
        path: "/folders/{folder}".into(),
        body: None,
        success_status: 200,
        body_limit: None,
        upload: Some(UploadBinding {
            argument: "file".into(),
            max_bytes: 1024,
            accept: accept.iter().map(|range| (*range).to_owned()).collect(),
        }),
    }
}

#[test]
fn an_upload_binds_with_its_other_arguments_in_the_url() {
    let mut builder = builder();
    builder
        .bind("test.put", upload(&["text/plain", "image/*"]))
        .unwrap();
    let description = builder.finish().unwrap();
    let plan = &description.plans()["test.put"];
    assert_eq!(plan.path_parameters[0].name, "folder");
    assert_eq!(plan.query_parameters[0].name, "name");
    assert_eq!(plan.binding.upload.as_ref().unwrap().max_bytes, 1024);
}

#[test]
fn an_upload_that_can_t_work_is_refused_when_bound() {
    let refused = [
        (
            "on GET",
            HttpBinding {
                method: HttpMethod::Get,
                ..upload(&[])
            },
        ),
        (
            "on DELETE",
            HttpBinding {
                method: HttpMethod::Delete,
                ..upload(&[])
            },
        ),
        (
            "beside a JSON body",
            HttpBinding {
                body: Some("name".into()),
                ..upload(&[])
            },
        ),
        (
            "with body_limit",
            HttpBinding {
                body_limit: Some(10),
                ..upload(&[])
            },
        ),
        (
            "of no bytes",
            HttpBinding {
                upload: Some(UploadBinding {
                    max_bytes: 0,
                    ..upload(&[]).upload.unwrap()
                }),
                ..upload(&[])
            },
        ),
        ("taking a malformed type", upload(&["text"])),
        (
            "in the path",
            HttpBinding {
                path: "/folders/{file}".into(),
                ..upload(&[])
            },
        ),
        (
            "named after a JSON argument",
            HttpBinding {
                upload: Some(UploadBinding {
                    argument: "name".into(),
                    ..upload(&[]).upload.unwrap()
                }),
                ..upload(&[])
            },
        ),
    ];
    for (case, binding) in refused {
        let mut builder = builder();
        assert!(
            matches!(builder.bind("test.put", binding), Err(Error::Binding(_))),
            "{case}"
        );
    }
}

#[test]
fn a_content_type_is_taken_by_its_type_and_subtype_or_a_wildcard() {
    let accept = vec!["text/plain".to_owned(), "image/*".to_owned()];
    assert!(accepted(&accept, Some("text/plain")));
    assert!(accepted(&accept, Some("Text/Plain; charset=utf-8")));
    assert!(accepted(&accept, Some("image/png")));
    assert!(!accepted(&accept, Some("text/html")));
    assert!(!accepted(&accept, Some("application/pdf")));
    assert!(!accepted(&accept, None));
    assert!(!accepted(&accept, Some("garbage")));
    // Nothing declared: any type, or none.
    assert!(accepted(&[], None));
    assert!(accepted(&[], Some("application/zip")));

    assert!(media_range("application/vnd.ms-excel"));
    assert!(media_range("audio/*"));
    for malformed in [
        "text",
        "*/*",
        "Text/Plain",
        "text/",
        "/plain",
        "text/plain; q=1",
    ] {
        assert!(!media_range(malformed), "{malformed}");
    }
}
