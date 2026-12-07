#![cfg(feature = "http")]

//! An operation can take a larger (or smaller) JSON body than the default:
//! `#[http(post = "…", body = "…", body_limit = …)]`.

use serde::{Deserialize, Serialize};
use splinekit::http::{axum, reqwest, DeclaredErrors, HttpExt, StatusCode, MAX_BODY_BYTES};
use splinekit::Schema;

#[derive(Debug, Serialize, Deserialize, Schema, splinekit::http::Error)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum Problem {
    #[http(status = StatusCode::CONFLICT)]
    Busy,
}

#[derive(Debug, Serialize, Deserialize, Schema)]
#[serde(deny_unknown_fields)]
pub struct Note {
    text: String,
}

const LARGE: usize = 8 * 1024 * 1024;

pub mod notes {
    use super::{Note, Problem};

    #[splinekit::contract]
    pub trait Notes {
        /// A note of up to 8 MiB.
        #[mutation]
        #[http(post = "/large", body = "note", body_limit = crate::LARGE)]
        async fn large(&self, note: Note) -> Result<u32, Problem>;

        /// A note within the default limit.
        #[mutation]
        #[http(post = "/small", body = "note")]
        async fn small(&self, note: Note) -> Result<u32, Problem>;
    }
}

struct Backend;

impl notes::Notes for Backend {
    async fn large(&self, note: Note) -> Result<u32, Problem> {
        Ok(u32::try_from(note.text.len()).unwrap())
    }

    async fn small(&self, note: Note) -> Result<u32, Problem> {
        Ok(u32::try_from(note.text.len()).unwrap())
    }
}

async fn serve(router: axum::Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    base
}

fn note(bytes: usize) -> String {
    // The JSON around the text is 11 bytes: {"text":""}.
    format!("{{\"text\":\"{}\"}}", "x".repeat(bytes - 11))
}

#[test]
fn the_plan_carries_each_operation_s_limit() {
    let description = notes::http::describe().unwrap();
    assert_eq!(
        description.plans()["notes.large"].binding.body_limit(),
        LARGE
    );
    assert_eq!(
        description.plans()["notes.small"].binding.body_limit(),
        MAX_BODY_BYTES
    );
}

#[tokio::test]
async fn a_route_takes_bodies_up_to_its_own_limit() {
    let base = serve(notes::shared(Backend).http(DeclaredErrors).unwrap()).await;
    let http = reqwest::Client::new();
    let post = |path: &str, body: String| {
        http.post(format!("{base}{path}"))
            .header("content-type", "application/json")
            .body(body)
            .send()
    };
    let three_mib = 3 * 1024 * 1024;

    let response = post("/large", note(three_mib)).await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(
        response.json::<u32>().await.unwrap(),
        u32::try_from(three_mib - 11).unwrap()
    );
    let response = post("/large", note(LARGE)).await.unwrap();
    assert_eq!(response.status(), 200, "exactly the limit is taken");

    for (path, bytes) in [("/large", LARGE + 1), ("/small", three_mib)] {
        let response = post(path, note(bytes)).await.unwrap();
        assert_eq!(response.status(), 413, "{path} with {bytes} bytes");
        let problem: serde_json::Value = response.json().await.unwrap();
        assert_eq!(problem["code"], "body_too_large");
    }
}
