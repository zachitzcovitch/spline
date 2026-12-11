#![cfg(feature = "http")]

//! Uploads: an operation whose request body is one file's bytes,
//! `#[http(put = "…", upload = "…", max_bytes = …)]`. The other arguments
//! travel in the path and query, so the server has them (and can refuse)
//! before the first byte of the file.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use bytes::Bytes;
use serde::{Deserialize, Serialize};
use splinekit::http::contract::UploadBinding;
use splinekit::http::{axum, reqwest, CallError, DeclaredErrors, HttpExt, StatusCode};
use splinekit::runtime::InProcessExt;
use splinekit::{Schema, Upload};

#[derive(Debug, PartialEq, Serialize, Deserialize, Schema, splinekit::http::Error)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum Refused {
    /// Refused before a byte of the file was read.
    #[http(status = StatusCode::CONFLICT)]
    NameTaken,
    /// The file couldn't be read to its end.
    #[http(status = StatusCode::BAD_REQUEST)]
    Unread,
}

#[derive(Debug, PartialEq, Serialize, Deserialize, Schema)]
#[serde(deny_unknown_fields)]
pub struct Stored {
    folder: String,
    name: String,
    bytes: u32,
    /// The length the request stated (its `Content-Length`), when it did.
    declared: Option<u32>,
    content_type: Option<String>,
    overwrite: bool,
}

const MAX: u64 = 64 * 1024;

pub mod files {
    use super::{Refused, Stored};

    #[splinekit::contract]
    pub trait Files {
        /// Store one file under `name`.
        #[mutation]
        #[http(
            put = "/folders/{folder}/files/{name}",
            upload = "file",
            max_bytes = crate::MAX,
            accept = ["text/plain", "application/pdf"]
        )]
        async fn put_file(
            &self,
            folder: String,
            name: String,
            overwrite: Option<bool>,
            file: splinekit::Upload,
        ) -> Result<Stored, Refused>;
    }
}

#[derive(Clone, Default)]
struct Backend {
    /// How many files were read from their first byte.
    reads: Arc<AtomicUsize>,
}

impl files::Files for Backend {
    async fn put_file(
        &self,
        folder: String,
        name: String,
        overwrite: Option<bool>,
        file: Upload,
    ) -> Result<Stored, Refused> {
        if name == "taken" {
            return Err(Refused::NameTaken);
        }
        self.reads.fetch_add(1, Ordering::SeqCst);
        let content_type = file.content_type().map(str::to_owned);
        let declared = file.length().map(|length| u32::try_from(length).unwrap());
        let bytes = file.into_bytes().await.map_err(|_| Refused::Unread)?;
        Ok(Stored {
            folder,
            name,
            bytes: u32::try_from(bytes.len()).unwrap(),
            declared,
            content_type,
            overwrite: overwrite.unwrap_or(false),
        })
    }
}

async fn serve(backend: Backend) -> String {
    let router = files::shared(backend).http(DeclaredErrors).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    base
}

fn text(bytes: u64) -> Upload {
    Upload::bytes(Bytes::from(vec![b'x'; usize::try_from(bytes).unwrap()]))
        .with_content_type("text/plain")
}

#[test]
fn the_plan_carries_the_upload_and_the_input_leaves_it_out() {
    let description = files::http::describe().unwrap();
    let plan = &description.plans()["files.put_file"];
    assert_eq!(
        plan.binding.upload,
        Some(UploadBinding {
            argument: "file".into(),
            max_bytes: MAX,
            accept: vec!["text/plain".into(), "application/pdf".into()],
        })
    );
    assert_eq!(plan.binding.body, None);
    // The file is no JSON value: the operation's JSON arguments are the rest.
    let names: Vec<&str> = plan
        .query_parameters
        .iter()
        .chain(&plan.path_parameters)
        .map(|parameter| parameter.name.as_str())
        .collect();
    assert_eq!(names, ["overwrite", "folder", "name"]);
}

#[tokio::test]
async fn the_client_sends_a_file_and_its_fields() {
    let base = serve(Backend::default()).await;
    let client = files::http::Client::new(&base).unwrap();
    let stored = client
        .put_file("notes".into(), "a b.txt".into(), Some(true), text(5))
        .await
        .unwrap();
    assert_eq!(
        stored,
        Stored {
            folder: "notes".into(),
            name: "a b.txt".into(),
            bytes: 5,
            declared: Some(5),
            content_type: Some("text/plain".into()),
            overwrite: true,
        }
    );
    // Exactly the limit is taken.
    let stored = client
        .put_file("notes".into(), "full.txt".into(), None, text(MAX))
        .await
        .unwrap();
    assert_eq!(u64::from(stored.bytes), MAX);
}

#[tokio::test]
async fn the_client_sends_a_file_from_disk_or_a_stream() {
    let base = serve(Backend::default()).await;
    let client = files::http::Client::new(&base).unwrap();
    let dir = std::env::temp_dir().join(format!("splinekit-upload-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("on-disk.pdf");
    std::fs::write(&path, vec![b'%'; 3000]).unwrap();
    let stored = client
        .put_file(
            "notes".into(),
            "on-disk.pdf".into(),
            None,
            Upload::path(&path).with_content_type("application/pdf"),
        )
        .await
        .unwrap();
    assert_eq!(stored.bytes, 3000);
    assert_eq!(stored.declared, Some(3000), "a file's length is stated");
    assert_eq!(stored.content_type.as_deref(), Some("application/pdf"));

    let chunks = futures_util::stream::iter(
        [Bytes::from_static(b"one "), Bytes::from_static(b"two")].map(Ok::<_, std::io::Error>),
    );
    let stored = client
        .put_file(
            "notes".into(),
            "streamed.txt".into(),
            None,
            Upload::stream(Some(7), chunks).with_content_type("text/plain"),
        )
        .await
        .unwrap();
    assert_eq!(stored.bytes, 7);
    assert_eq!(
        stored.declared,
        Some(7),
        "a stream's known length is stated"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn a_file_over_the_limit_is_refused_before_it_is_read() {
    let backend = Backend::default();
    let reads = Arc::clone(&backend.reads);
    let base = serve(backend).await;
    // Its declared length says it's too large: refused before any byte.
    let response = reqwest::Client::new()
        .put(format!("{base}/folders/notes/files/big.txt"))
        .header("content-type", "text/plain")
        .body(vec![b'x'; usize::try_from(MAX + 1).unwrap()])
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 413);
    let problem: serde_json::Value = response.json().await.unwrap();
    assert_eq!(problem["code"], "body_too_large");
    assert_eq!(reads.load(Ordering::SeqCst), 0, "never read");

    // The generated client knows the limit: it doesn't send one that's over.
    let client = files::http::Client::new(&base).unwrap();
    let error = client
        .put_file("notes".into(), "big.txt".into(), None, text(MAX + 1))
        .await
        .unwrap_err();
    assert!(matches!(&error, CallError::Encode(_)), "{error:?}");
    assert_eq!(reads.load(Ordering::SeqCst), 0, "never read");
}

/// A file or a stream known to be over the operation's limit isn't sent: the
/// server would refuse it, maybe while it's still being sent.
#[tokio::test]
async fn the_client_does_not_send_a_file_known_to_be_too_large() {
    let backend = Backend::default();
    let reads = Arc::clone(&backend.reads);
    let base = serve(backend).await;
    let client = files::http::Client::new(&base).unwrap();
    let dir = std::env::temp_dir().join(format!("splinekit-upload-large-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("large.txt");
    std::fs::write(&path, vec![b'x'; usize::try_from(MAX + 1).unwrap()]).unwrap();
    let error = client
        .put_file(
            "notes".into(),
            "large.txt".into(),
            None,
            Upload::path(&path).with_content_type("text/plain"),
        )
        .await
        .unwrap_err();
    assert!(matches!(&error, CallError::Encode(_)), "{error:?}");
    let chunks = futures_util::stream::iter(
        (0..17).map(|_| Ok::<_, std::io::Error>(Bytes::from(vec![b'x'; 4096]))),
    );
    let error = client
        .put_file(
            "notes".into(),
            "streamed.txt".into(),
            None,
            Upload::stream(Some(17 * 4096), chunks).with_content_type("text/plain"),
        )
        .await
        .unwrap_err();
    assert!(matches!(&error, CallError::Encode(_)), "{error:?}");
    // One that isn't there can't be read.
    let error = client
        .put_file(
            "notes".into(),
            "missing.txt".into(),
            None,
            Upload::path(dir.join("missing.txt")),
        )
        .await
        .unwrap_err();
    assert!(matches!(&error, CallError::Encode(_)), "{error:?}");
    assert_eq!(reads.load(Ordering::SeqCst), 0, "never read");
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn a_file_that_turns_out_too_large_while_read_is_refused() {
    let base = serve(Backend::default()).await;
    // No declared length (chunked): found out as it's read.
    let chunks = futures_util::stream::iter(
        (0..17).map(|_| Ok::<_, std::io::Error>(Bytes::from(vec![b'x'; 4096]))),
    );
    let response = reqwest::Client::new()
        .put(format!("{base}/folders/notes/files/sneaky.txt"))
        .header("content-type", "text/plain")
        .body(reqwest::Body::wrap_stream(chunks))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 413);
    let problem: serde_json::Value = response.json().await.unwrap();
    assert_eq!(problem["code"], "body_too_large");
}

#[tokio::test]
async fn a_file_of_a_kind_the_operation_does_not_take_is_refused() {
    let backend = Backend::default();
    let reads = Arc::clone(&backend.reads);
    let base = serve(backend).await;
    let put = |content_type: Option<&'static str>| {
        let mut request = reqwest::Client::new()
            .put(format!("{base}/folders/notes/files/picture.png"))
            .body(vec![1_u8, 2, 3]);
        if let Some(content_type) = content_type {
            request = request.header("content-type", content_type);
        }
        request.send()
    };
    for content_type in [Some("image/png"), None] {
        let response = put(content_type).await.unwrap();
        assert_eq!(response.status(), 415, "{content_type:?}");
        let problem: serde_json::Value = response.json().await.unwrap();
        assert_eq!(problem["code"], "unsupported_media_type");
    }
    // Parameters after the type are fine.
    let response = put(Some("text/plain; charset=utf-8")).await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(reads.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn the_handler_may_refuse_before_reading_the_file() {
    let backend = Backend::default();
    let reads = Arc::clone(&backend.reads);
    let base = serve(backend).await;
    let client = files::http::Client::new(&base).unwrap();
    let error = client
        .put_file("notes".into(), "taken".into(), None, text(10))
        .await
        .unwrap_err();
    assert!(
        matches!(
            error,
            CallError::Application {
                error: Refused::NameTaken,
                ..
            }
        ),
        "{error:?}"
    );
    assert_eq!(reads.load(Ordering::SeqCst), 0);
}

#[test]
fn only_bytes_and_files_on_disk_can_be_sent_again() {
    assert!(Upload::bytes(Bytes::from_static(b"x"))
        .try_clone()
        .is_some());
    assert!(Upload::path("/tmp/anything").try_clone().is_some());
    let once = futures_util::stream::iter([Ok::<_, std::io::Error>(Bytes::from_static(b"x"))]);
    assert!(Upload::stream(Some(1), once).try_clone().is_none());
}

#[tokio::test]
async fn an_in_process_call_hands_the_file_through() {
    let client = files::shared(Backend::default()).in_process().unwrap();
    let stored = client
        .put_file("notes".into(), "local.txt".into(), None, text(12))
        .await
        .unwrap();
    assert_eq!(stored.bytes, 12);
}

/// A transport can hand an upload, stream and all, to a router in the same
/// process (as tests and embedded servers do).
#[tokio::test]
async fn a_transport_hands_an_upload_to_a_router_in_process() {
    use splinekit::runtime::tower::ServiceExt;
    let router = files::shared(Backend::default())
        .http(DeclaredErrors)
        .unwrap();
    let transport =
        splinekit::runtime::tower::service_fn(move |request: splinekit::http::HttpRequest| {
            let router = router.clone();
            async move {
                let (parts, body) = request.into_parts();
                let response = router
                    .oneshot(axum::extract::Request::from_parts(
                        parts,
                        axum::body::Body::from(body),
                    ))
                    .await?;
                let (parts, body) = response.into_parts();
                let body = axum::body::to_bytes(body, 1 << 20).await?;
                Ok::<_, splinekit::runtime::BoxError>(axum::http::Response::from_parts(parts, body))
            }
        });
    let client = files::http::Client::with_transport("http://files.test", transport).unwrap();
    let chunks = futures_util::stream::iter(
        [Bytes::from_static(b"in "), Bytes::from_static(b"process")].map(Ok::<_, std::io::Error>),
    );
    let stored = client
        .put_file(
            "notes".into(),
            "local.txt".into(),
            None,
            Upload::stream(None, chunks).with_content_type("text/plain"),
        )
        .await
        .unwrap();
    assert_eq!(stored.bytes, 10);
}

/// A stream that yields more than the length it stated isn't cut off at
/// that length and stored as if whole: the call fails (review of piece 7,
/// S3). One that yields fewer fails too.
#[tokio::test]
async fn a_stream_that_isnt_its_stated_length_fails_rather_than_being_cut() {
    let base = serve(Backend::default()).await;
    let client = files::http::Client::new(&base).unwrap();
    for yielded in [20_usize, 5] {
        let stream =
            futures_util::stream::iter([Ok::<_, std::io::Error>(Bytes::from(vec![b'x'; yielded]))]);
        let upload = Upload::stream(Some(10), stream).with_content_type("text/plain");
        let result = client
            .put_file(
                "notes".into(),
                format!("stated-{yielded}.txt"),
                None,
                upload,
            )
            .await;
        assert!(result.is_err(), "{yielded} bytes stated as 10: {result:?}");
    }
}

/// A body sent with a content coding (gzip) is refused, not handed over as
/// the compressed bytes; `identity` is no coding (review of piece 7, S6).
#[tokio::test]
async fn a_coded_body_is_refused_rather_than_stored_compressed() {
    let base = serve(Backend::default()).await;
    // Empty list elements are no coding (RFC 9110 §5.6.1).
    for (coding, status) in [
        ("gzip", 415),
        ("identity, gzip", 415),
        ("identity", 200),
        ("", 200),
        ("identity, ", 200),
    ] {
        let response = reqwest::Client::new()
            .put(format!("{base}/folders/notes/files/coded.txt"))
            .header("content-type", "text/plain")
            .header("content-encoding", coding)
            .body(vec![b'x'; 10])
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), status, "{coding}");
    }
}
