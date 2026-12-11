//! A contract that declares where its RFC 9457 problem types live: the server
//! stamps `type` on every error, and both clients accept only problem details
//! carrying the service's own type for their code, so a proxy's or gateway's
//! JSON can't pass as the service's answer.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use splinekit::http::{
    axum, reqwest, CallError, DeclaredErrors, Fault, HttpExt, RequestContext, StatusCode,
};
use splinekit::Schema;

const BASE: &str = "https://example.test/errors";

#[derive(Debug, PartialEq, Serialize, Deserialize, Schema, splinekit::http::Error)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum OrderError {
    #[http(status = StatusCode::NOT_FOUND)]
    OrderMissing,
}

pub mod orders {
    use super::OrderError;

    #[splinekit::contract]
    #[http(problem_types = "https://example.test/errors")]
    pub trait Orders {
        #[query]
        #[http(get = "/orders/{id}")]
        async fn get(&self, id: u8) -> Result<(), OrderError>;
    }
}

pub mod plain {
    use super::OrderError;

    #[splinekit::contract]
    pub trait Plain {
        #[query]
        #[http(get = "/plain/{id}")]
        async fn get(&self, id: u8) -> Result<(), OrderError>;
    }
}

pub mod refunds {
    use super::OrderError;

    #[splinekit::contract]
    #[http(problem_types = "https://example.test/errors")]
    pub trait Refunds {
        #[query]
        #[http(get = "/refunds/{id}")]
        async fn get(&self, id: u8) -> Result<(), OrderError>;
    }
}

splinekit::api! {
    pub mod mixed {
        orders: crate::orders,
        plain: crate::plain,
    }
}

splinekit::api! {
    pub mod agreeing {
        orders: crate::orders,
        refunds: crate::refunds,
    }
}

struct Backend;
impl orders::Orders for Backend {
    async fn get(&self, id: u8) -> Result<(), OrderError> {
        if id == 0 {
            Err(OrderError::OrderMissing)
        } else {
            Ok(())
        }
    }
}
impl refunds::Refunds for Backend {
    async fn get(&self, _id: u8) -> Result<(), OrderError> {
        Err(OrderError::OrderMissing)
    }
}
impl plain::Plain for Backend {
    async fn get(&self, _id: u8) -> Result<(), OrderError> {
        Err(OrderError::OrderMissing)
    }
}

struct Running {
    base: String,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Running {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn serve(router: axum::Router) -> Running {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    Running { base, task }
}

async fn get(http: &reqwest::Client, url: String, deny: bool) -> (u16, Value) {
    let mut request = http.get(url);
    if deny {
        request = request.header("x-deny", "1");
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap())
}

#[tokio::test]
async fn the_server_stamps_the_problem_type_on_every_error() {
    let router = orders::http::router_with(
        |context: RequestContext| async move {
            if context.headers.contains_key("x-deny") {
                Err(Fault::new(403, "access_denied", "not yours"))
            } else {
                Ok(Arc::new(Backend))
            }
        },
        DeclaredErrors,
    )
    .unwrap()
    .merge(plain::http::router(Backend, DeclaredErrors).unwrap());
    let server = serve(router).await;
    let http = reqwest::Client::new();
    let base = &server.base;

    // An application error, a fault from decoding the input, and a fault from
    // the service factory all carry the type for their code.
    assert_eq!(
        get(&http, format!("{base}/orders/0"), false).await,
        (
            404,
            json!({ "type": format!("{BASE}/order-missing"), "status": 404, "code": "order_missing" })
        )
    );
    let (status, invalid) = get(&http, format!("{base}/orders/nine"), false).await;
    assert_eq!(status, 400);
    assert_eq!(invalid["type"], format!("{BASE}/invalid-request"));
    assert_eq!(invalid["code"], "invalid_request");
    assert_eq!(
        get(&http, format!("{base}/orders/1"), true).await,
        (
            403,
            json!({
                "type": format!("{BASE}/access-denied"),
                "status": 403,
                "code": "access_denied",
                "detail": "not yours",
            })
        )
    );

    // A contract that declares no problem types sends none.
    assert_eq!(
        get(&http, format!("{base}/plain/1"), false).await,
        (404, json!({ "status": 404, "code": "order_missing" }))
    );

    // A single operation's router stamps it too.
    let operation = serve(
        orders::http::get::router(orders::get::Service::new(Arc::new(Backend)), DeclaredErrors)
            .unwrap(),
    )
    .await;
    assert_eq!(
        get(&http, format!("{}/orders/0", operation.base), false)
            .await
            .1["type"],
        format!("{BASE}/order-missing")
    );

    // The generated clients read the service's own answers as before.
    let client = orders::http::Client::new(base).unwrap();
    assert!(matches!(
        client.get(0).await,
        Err(CallError::Application {
            error: OrderError::OrderMissing,
            ..
        })
    ));
    client.get(1).await.unwrap();
}

/// A stand-in for whatever answers at the service's address: its own
/// problem details, or a proxy's.
fn answering(body: Value, status: u16) -> axum::Router {
    axum::Router::new().route(
        "/orders/{id}",
        axum::routing::get(move || {
            let body = body.clone();
            async move {
                axum::response::Response::builder()
                    .status(status)
                    .header("content-type", "application/problem+json")
                    .body(axum::body::Body::from(body.to_string()))
                    .unwrap()
            }
        }),
    )
}

#[tokio::test]
async fn the_rust_client_accepts_only_the_services_problem_types() {
    let genuine_fault = json!({
        "type": format!("{BASE}/access-denied"), "status": 403, "code": "access_denied",
    });
    let server = serve(answering(genuine_fault, 403)).await;
    let client = orders::http::Client::new(&server.base).unwrap();
    let Err(CallError::Framework { fault, .. }) = client.get(1).await else {
        panic!("expected the service's fault")
    };
    assert_eq!(fault.code, "access_denied");

    let genuine_error = json!({
        "type": format!("{BASE}/order-missing"), "status": 404, "code": "order_missing",
    });
    let server = serve(answering(genuine_error, 404)).await;
    let client = orders::http::Client::new(&server.base).unwrap();
    assert!(matches!(
        client.get(1).await,
        Err(CallError::Application {
            error: OrderError::OrderMissing,
            ..
        })
    ));

    // A gateway's JSON in the same shape, with no type, a type of its own,
    // or the service's type for a different code.
    for body in [
        json!({ "status": 502, "code": "bad_gateway", "detail": "upstream 10.0.3.4 timed out" }),
        json!({ "type": "about:blank", "status": 502, "code": "bad_gateway" }),
        json!({ "type": format!("{BASE}/order-missing"), "status": 502, "code": "bad_gateway" }),
    ] {
        let server = serve(answering(body.clone(), 502)).await;
        let client = orders::http::Client::new(&server.base).unwrap();
        assert!(
            matches!(
                client.get(1).await,
                Err(CallError::Http { status: 502, .. })
            ),
            "{body} passed as the service's answer"
        );
    }
}

#[tokio::test]
async fn an_application_whose_contracts_agree_checks_the_base_in_one_client() {
    assert_eq!(
        agreeing::http::describe().unwrap().problem_types(),
        Some(BASE)
    );
    let server = serve(agreeing::shared(Backend).http(DeclaredErrors).unwrap()).await;
    let client = agreeing::http::Client::new(&server.base).unwrap();
    assert!(matches!(
        client.refunds().get(1).await,
        Err(CallError::Application {
            error: OrderError::OrderMissing,
            ..
        })
    ));

    let proxy = json!({ "status": 502, "code": "bad_gateway" });
    let server = serve(answering(proxy, 502)).await;
    let client = agreeing::http::Client::new(&server.base).unwrap();
    assert!(matches!(
        client.orders().get(1).await,
        Err(CallError::Http { status: 502, .. })
    ));

    let typescript = splinekit_typescript::Typescript::new()
        .export_http_application(&agreeing::http::describe().unwrap(), "Agreeing")
        .unwrap()
        .source;
    assert!(typescript.contains(&format!("const problemTypes: string | null = \"{BASE}\";")));
}

#[test]
fn descriptions_carry_the_base_and_an_application_must_agree_on_it() {
    assert_eq!(
        orders::http::describe().unwrap().problem_types(),
        Some(BASE)
    );
    assert_eq!(plain::http::describe().unwrap().problem_types(), None);
    // One client serves a whole application, so its contracts must agree.
    let error = mixed::http::describe().unwrap_err().to_string();
    assert!(error.contains("same problem types"), "{error}");
}

#[tokio::test]
async fn the_typescript_client_accepts_only_the_services_problem_types() {
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/problem-types")
        .join(std::process::id().to_string());
    std::fs::create_dir_all(&directory).unwrap();
    std::fs::write(directory.join("package.json"), "{\"type\":\"module\"}").unwrap();
    let generated = splinekit_typescript::Typescript::new()
        .export_http_client(&orders::http::describe().unwrap(), "Orders")
        .unwrap()
        .source;
    std::fs::write(directory.join("orders.ts"), generated).unwrap();
    std::fs::write(
        directory.join("check.mjs"),
        r#"import assert from "node:assert/strict";
import { createOrdersClient } from "./orders.ts";

const BASE = "https://example.test/errors";
// A failure that came with a response carries its headers; compare the rest.
const bare = (result) => {
  assert.ok(result.error.headers instanceof Headers);
  const { headers: _headers, ...error } = result.error;
  return { ok: result.ok, error };
};
const answering = (body, status) => createOrdersClient("http://127.0.0.1:9", {
  fetch: async () => new Response(JSON.stringify(body), {
    status, headers: { "content-type": "application/problem+json" },
  }),
});

assert.deepEqual(
  bare(await answering({ type: `${BASE}/order-missing`, status: 404, code: "order_missing" }, 404).get(1)),
  { ok: false, error: { kind: "application", status: 404, value: { code: "order_missing" } } },
);
assert.deepEqual(
  bare(await answering({ type: `${BASE}/access-denied`, status: 403, code: "access_denied", detail: "no" }, 403).get(1)),
  { ok: false, error: { kind: "framework", status: 403, code: "access_denied", detail: "no" } },
);
for (const body of [
  { status: 502, code: "bad_gateway", detail: "upstream 10.0.3.4 timed out" },
  { type: "about:blank", status: 502, code: "bad_gateway" },
  { type: `${BASE}/order-missing`, status: 502, code: "bad_gateway" },
]) {
  assert.deepEqual(bare(await answering(body, 502).get(1)), { ok: false, error: { kind: "http", status: 502 } },
    `${JSON.stringify(body)} passed as the service's answer`);
}
"#,
    )
    .unwrap();
    let output = tokio::time::timeout(
        Duration::from_secs(30),
        tokio::process::Command::new("node")
            .arg(directory.join("check.mjs"))
            .kill_on_drop(true)
            .output(),
    )
    .await
    .unwrap()
    .unwrap();
    std::fs::remove_dir_all(&directory).unwrap();
    assert!(
        output.status.success(),
        "TypeScript problem types check failed:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Like [`answering`], with a request id on the answer.
fn answering_traced(body: String, status: u16, content_type: &'static str) -> axum::Router {
    axum::Router::new().route(
        "/orders/{id}",
        axum::routing::get(move || {
            let body = body.clone();
            async move {
                axum::response::Response::builder()
                    .status(status)
                    .header("content-type", content_type)
                    .header("x-request-id", "req-7")
                    .body(axum::body::Body::from(body))
                    .unwrap()
            }
        }),
    )
}

/// Every failure that came with a response keeps its headers (a request id,
/// a `Retry-After`), as the TypeScript client's do.
#[tokio::test]
async fn a_rust_failure_that_came_with_a_response_keeps_its_headers() {
    let answers = [
        (json!({ "type": format!("{BASE}/order-missing"), "status": 404, "code": "order_missing" }).to_string(), 404, "application/problem+json"),
        (json!({ "type": format!("{BASE}/access-denied"), "status": 403, "code": "access_denied" }).to_string(), 403, "application/problem+json"),
        ("<html>bad gateway</html>".to_owned(), 502, "text/html"),
        ("{".to_owned(), 200, "application/json"),
    ];
    let mut kinds = Vec::new();
    for (body, status, content_type) in answers {
        let server = serve(answering_traced(body, status, content_type)).await;
        let client = orders::http::Client::new(&server.base).unwrap();
        let error = client.get(1).await.expect_err("a failure");
        kinds.push(match &error {
            CallError::Application {
                error: OrderError::OrderMissing,
                ..
            } => "application",
            CallError::Framework { fault, .. } if fault.code == "access_denied" => "framework",
            CallError::Http { status: 502, .. } => "http",
            CallError::Protocol { .. } => "protocol",
            other => panic!("unexpected {other:?}"),
        });
        assert_eq!(
            error
                .headers()
                .and_then(|headers| headers.get("x-request-id"))
                .and_then(|value| value.to_str().ok()),
            Some("req-7"),
            "{error:?} keeps its response's headers"
        );
    }
    assert_eq!(kinds, ["application", "framework", "http", "protocol"]);
    // A call that never reached the service has none.
    let client = orders::http::Client::new("http://127.0.0.1:9").unwrap();
    let error = client.get(1).await.expect_err("nothing listens there");
    assert!(matches!(error, CallError::Transport(_)), "{error:?}");
    assert!(error.headers().is_none());
}
