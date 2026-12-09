mod support;

use serde_json::json;
use splinekit::http::{DeclaredErrors, StatusCode};
use splinekit::Schema;
use splinekit_openapi::OpenApi;

#[derive(Debug, serde::Serialize, serde::Deserialize, Schema, splinekit::http::Error)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum Refused {
    #[http(status = StatusCode::CONFLICT)]
    Taken,
}

pub mod files {
    use super::Refused;

    #[splinekit::contract(namespace = "files")]
    pub trait Files {
        /// Store one file.
        #[mutation]
        #[http(
            put = "/files/{name}",
            upload = "file",
            max_bytes = 2048,
            accept = ["text/plain", "image/*"]
        )]
        async fn put(&self, name: String, file: splinekit::Upload) -> Result<u32, Refused>;

        /// Store bytes of any kind.
        #[mutation]
        #[http(post = "/blobs", upload = "blob", max_bytes = 10)]
        async fn blob(&self, blob: splinekit::Upload) -> Result<u32, Refused>;
    }
}

#[test]
fn an_upload_s_body_is_its_file_s_bytes() {
    let doc = OpenApi::new("Files", "1")
        .export_contract(&files::http::describe_with(&DeclaredErrors).unwrap())
        .unwrap();
    let json = doc.as_json();
    // OpenAPI 3.1: raw bytes are a media type with no schema (a schema
    // would describe a JSON value).
    let binary = json!({});

    let put = &json["paths"]["/files/{name}"]["put"];
    assert_eq!(
        put["requestBody"]["content"],
        json!({"text/plain": binary, "image/*": binary})
    );
    assert_eq!(put["requestBody"]["required"], true);
    let described = put["requestBody"]["description"].as_str().unwrap();
    assert!(
        described.contains("2048") && described.contains("text/plain, image/*"),
        "{described}"
    );
    assert!(put["description"]
        .as_str()
        .unwrap()
        .contains("refused before the body is read"));
    // The file is the body, not a parameter.
    let parameters: Vec<&str> = put["parameters"]
        .as_array()
        .unwrap()
        .iter()
        .map(|parameter| parameter["name"].as_str().unwrap())
        .collect();
    assert_eq!(parameters, ["name"]);
    assert!(put["responses"].get("413").is_some());
    assert!(
        put["responses"].get("415").is_some(),
        "only some types are taken"
    );

    let blob = &json["paths"]["/blobs"]["post"];
    assert_eq!(
        blob["requestBody"]["content"],
        json!({"application/octet-stream": binary})
    );
    assert!(
        blob["responses"].get("415").is_some(),
        "any type is taken, but not a content coding"
    );

    // The document is valid OpenAPI.
    support::independent(&doc, json!([]));
}
