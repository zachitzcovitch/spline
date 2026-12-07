#![cfg(all(feature = "http", feature = "serde_json"))]

//! Any JSON value the server accepts comes back through the generated client:
//! a `serde_json::Value` as deep as serde_json parses (128 levels) isn't
//! refused by the client's traversal limit.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use splinekit::http::{axum, DeclaredErrors, HttpExt, StatusCode};
use splinekit::Schema;

#[derive(Debug, Serialize, Deserialize, Schema, splinekit::http::Error)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum Problem {
    #[http(status = StatusCode::CONFLICT)]
    Busy,
}

pub mod echo {
    use super::Problem;

    #[splinekit::contract]
    pub trait Echo {
        /// The value, back.
        #[mutation]
        #[http(post = "/echo", body = "value")]
        async fn echo(&self, value: serde_json::Value) -> Result<serde_json::Value, Problem>;
    }
}

struct Backend;

impl echo::Echo for Backend {
    async fn echo(&self, value: Value) -> Result<Value, Problem> {
        Ok(value)
    }
}

/// A value nested `levels` deep: lists and objects in turn.
fn nested(levels: usize) -> Value {
    (0..levels).fold(json!(null), |inner, level| {
        if level % 2 == 0 {
            json!([inner])
        } else {
            json!({ "deeper": inner })
        }
    })
}

#[tokio::test]
async fn a_value_as_deep_as_the_server_parses_comes_back() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let router: axum::Router = echo::shared(Backend).http(DeclaredErrors).unwrap();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    let client = echo::http::Client::new(&base).unwrap();
    for levels in [1, 40, 100, 126] {
        let value = nested(levels);
        assert_eq!(
            client.echo(value.clone()).await.unwrap(),
            value,
            "{levels} levels"
        );
    }
}
