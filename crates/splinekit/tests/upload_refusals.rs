#![cfg(feature = "http")]

//! A refusal sent before a large upload is read reaches the client as its
//! status, not as a reset connection: the server reads and drops what is
//! left of the body (up to the operation's limit, for a while) before it
//! closes, as a "lingering close" does.

use bytes::Bytes;
use serde::{Deserialize, Serialize};
use splinekit::http::{axum, reqwest, CallError, DeclaredErrors, HttpExt, StatusCode};
use splinekit::{Schema, Upload};

#[derive(Debug, PartialEq, Serialize, Deserialize, Schema, splinekit::http::Error)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum Refused {
    /// Refused before a byte of the file was read.
    #[http(status = StatusCode::CONFLICT)]
    NameTaken,
    /// Refused part-way through the file.
    #[http(status = StatusCode::UNPROCESSABLE_ENTITY)]
    TooMuch,
}

#[derive(Debug, PartialEq, Serialize, Deserialize, Schema)]
pub struct Stored {
    bytes: u32,
}

const MAX: u64 = 64 * 1024 * 1024;
const LARGE: usize = 16 * 1024 * 1024;

pub mod files {
    use super::{Refused, Stored};

    #[splinekit::contract]
    pub trait Files {
        /// Store one file under `name`.
        #[mutation]
        #[http(
            put = "/files/{name}",
            upload = "file",
            max_bytes = crate::MAX,
            accept = ["application/octet-stream"]
        )]
        async fn put_file(&self, name: String, file: splinekit::Upload) -> Result<Stored, Refused>;
    }
}

#[derive(Clone, Default)]
struct Backend;

impl files::Files for Backend {
    async fn put_file(&self, name: String, file: Upload) -> Result<Stored, Refused> {
        use futures_util::StreamExt;
        if name == "taken" {
            return Err(Refused::NameTaken);
        }
        let mut stream = file.into_stream();
        let mut read = 0_usize;
        while let Some(chunk) = stream.next().await {
            read += chunk.map_err(|_| Refused::TooMuch)?.len();
            // Stops reading part-way.
            if name == "partial" && read > 1024 * 1024 {
                return Err(Refused::TooMuch);
            }
        }
        Ok(Stored {
            bytes: u32::try_from(read).unwrap(),
        })
    }
}

async fn serve() -> String {
    let router = files::shared(Backend).http(DeclaredErrors).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    base
}

fn large() -> Upload {
    Upload::bytes(Bytes::from(vec![b'x'; LARGE])).with_content_type("application/octet-stream")
}

#[tokio::test]
async fn a_refusal_before_reading_a_large_file_arrives_as_its_status() {
    let base = serve().await;
    let client = files::http::Client::new(&base).unwrap();
    for _ in 0..3 {
        let error = client.put_file("taken".into(), large()).await.unwrap_err();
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
    }
}

#[tokio::test]
async fn a_refusal_part_way_through_a_large_file_arrives_as_its_status() {
    let base = serve().await;
    let client = files::http::Client::new(&base).unwrap();
    for _ in 0..3 {
        let error = client
            .put_file("partial".into(), large())
            .await
            .unwrap_err();
        assert!(
            matches!(
                error,
                CallError::Application {
                    error: Refused::TooMuch,
                    ..
                }
            ),
            "{error:?}"
        );
    }
}

#[tokio::test]
async fn an_unaccepted_type_on_a_large_file_arrives_as_415() {
    let base = serve().await;
    for _ in 0..3 {
        let response = reqwest::Client::new()
            .put(format!("{base}/files/notes"))
            .header("content-type", "image/png")
            .body(vec![b'x'; LARGE])
            .send()
            .await
            .expect("a response, not a reset connection");
        assert_eq!(response.status(), 415);
    }
}

/// A large file that arrives slowly (as over a real network): the refusal
/// still arrives as its status.
#[tokio::test]
async fn a_refusal_before_reading_a_slow_large_file_arrives_as_its_status() {
    let base = serve().await;
    let client = files::http::Client::new(&base).unwrap();
    for _ in 0..3 {
        let chunks = futures_util::stream::unfold(0_usize, |sent| async move {
            if sent >= LARGE {
                return None;
            }
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            Some((
                Ok::<_, std::io::Error>(Bytes::from(vec![b'x'; 64 * 1024])),
                sent + 64 * 1024,
            ))
        });
        let upload = Upload::stream(Some(LARGE as u64), Box::pin(chunks))
            .with_content_type("application/octet-stream");
        let error = client.put_file("taken".into(), upload).await.unwrap_err();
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
    }
}

/// A client that reads the response only once it has sent the whole file
/// (as a browser's upload may): the refusal still arrives as its status.
#[tokio::test]
async fn a_client_that_reads_only_after_sending_still_gets_the_refusal() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let base = serve().await;
    let address = base.trim_start_matches("http://").to_owned();
    for _ in 0..3 {
        let mut stream = tokio::net::TcpStream::connect(&address).await.unwrap();
        let head = format!(
            "PUT /files/taken HTTP/1.1\r\nhost: {address}\r\ncontent-type: application/octet-stream\r\ncontent-length: {LARGE}\r\n\r\n"
        );
        stream.write_all(head.as_bytes()).await.unwrap();
        let chunk = vec![b'x'; 64 * 1024];
        let mut sent = 0;
        while sent < LARGE {
            if stream.write_all(&chunk).await.is_err() {
                break;
            }
            sent += chunk.len();
        }
        let mut response = Vec::new();
        let read = stream.read_to_end(&mut response).await;
        let text = String::from_utf8_lossy(&response);
        assert!(
            text.starts_with("HTTP/1.1 409"),
            "sent {sent} of {LARGE}; read {read:?}: {:?}",
            text.chars().take(80).collect::<String>()
        );
    }
}
