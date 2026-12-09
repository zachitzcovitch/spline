use std::collections::{BTreeMap, BTreeSet};

use axum::body::{to_bytes, Body};
use axum::extract::{FromRequestParts, Path, Request};
use axum::http::{header, Extensions, HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{Map, Value};
use splinekit_http_contract::{HttpPlan, Scalar};

use crate::{json_content_type, ErrorPolicy, Fault, PROBLEM_CONTENT_TYPE};
use splinekit_http_contract::{problem_type, PROBLEM_MEMBERS};

/// Request-owned context, suitable for an asynchronous per-request service factory.
#[derive(Clone, Debug)]
pub struct RequestContext {
    pub method: Method,
    pub uri: Uri,
    pub headers: HeaderMap,
    pub extensions: Extensions,
}

impl RequestContext {
    pub fn from_request(request: &Request) -> Self {
        Self {
            method: request.method().clone(),
            uri: request.uri().clone(),
            headers: request.headers().clone(),
            extensions: request.extensions().clone(),
        }
    }
}

impl IntoResponse for Fault {
    /// Problem details without a `type`. Routes generated for a contract that
    /// declares problem types render faults with [`fault_response`] instead.
    fn into_response(self) -> Response {
        fault_response(self, None)
    }
}

/// A fault as problem details, with RFC 9457's `type` under `problem_types`
/// when the contract declares them.
pub fn fault_response(fault: Fault, problem_types: Option<&str>) -> Response {
    let status = StatusCode::from_u16(fault.status)
        .ok()
        .filter(|status| status.is_client_error() || status.is_server_error());
    let Some(status) = status else {
        return fault_response(Fault::internal(), problem_types);
    };
    let mut body = Map::new();
    if let Some(base) = problem_types {
        body.insert("type".into(), problem_type(base, &fault.code).into());
    }
    body.insert("status".into(), status.as_u16().into());
    body.insert("code".into(), fault.code.into());
    if let Some(detail) = fault.detail {
        body.insert("detail".into(), detail.into());
    }
    problem_response(status, serde_json::to_vec(&body).unwrap())
}

pub fn respond<T: Serialize, E: Serialize, P: ErrorPolicy<E>>(
    result: Result<T, E>,
    success: u16,
    policy: &P,
    problem_types: Option<&str>,
) -> Response {
    let internal = || fault_response(Fault::internal(), problem_types);
    match result {
        Ok(value) if success == 204 => match serde_json::to_value(value) {
            Ok(Value::Null) => {
                let mut response = Response::new(Body::empty());
                *response.status_mut() = StatusCode::NO_CONTENT;
                response
            }
            _ => internal(),
        },
        Ok(value) if matches!(success, 200 | 201) => match serde_json::to_vec(&value) {
            Ok(body) => json_response(StatusCode::from_u16(success).unwrap(), body),
            Err(_) => internal(),
        },
        Ok(_) => internal(),
        Err(error) => {
            let status = policy.status(&error);
            if !status.is_client_error() && !status.is_server_error() {
                return internal();
            }
            // The binding checked the error type: an object tagged by `code`
            // with no problem-detail members of its own. Add the status, and
            // the type when the contract declares its problem types.
            let Ok(Value::Object(fields)) = serde_json::to_value(error) else {
                return internal();
            };
            let Some(code) = fields.get("code").and_then(Value::as_str) else {
                return internal();
            };
            if PROBLEM_MEMBERS
                .iter()
                .any(|member| fields.contains_key(*member))
            {
                return internal();
            }
            let mut body = Map::new();
            if let Some(base) = problem_types {
                body.insert("type".into(), problem_type(base, code).into());
            }
            body.insert("status".into(), status.as_u16().into());
            body.extend(fields);
            match serde_json::to_vec(&body) {
                Ok(body) => problem_response(status, body),
                Err(_) => internal(),
            }
        }
    }
}

/// Translate a neutral Tower invocation into this binding's response envelopes.
pub fn respond_call<T: Serialize, E: Serialize, P: ErrorPolicy<E>>(
    result: Result<T, splinekit_runtime::CallError<E>>,
    success: u16,
    policy: &P,
    problem_types: Option<&str>,
) -> Response {
    match result {
        Ok(value) => respond(Ok::<_, E>(value), success, policy, problem_types),
        Err(splinekit_runtime::CallError::Application(error)) => {
            respond(Err::<T, _>(error), success, policy, problem_types)
        }
        Err(splinekit_runtime::CallError::Service(_)) => fault_response(
            Fault::new(500, "service_failure", "operation service failed"),
            problem_types,
        ),
    }
}

fn json_response(status: StatusCode, body: Vec<u8>) -> Response {
    typed_response(status, body, "application/json")
}

fn problem_response(status: StatusCode, body: Vec<u8>) -> Response {
    typed_response(status, body, PROBLEM_CONTENT_TYPE)
}

fn typed_response(status: StatusCode, body: Vec<u8>, content_type: &'static str) -> Response {
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static(content_type),
    );
    response
}

pub async fn decode<I: DeserializeOwned>(request: Request, plan: &HttpPlan) -> Result<I, Fault> {
    let (mut parts, body) = request.into_parts();
    let mut values = url_values(&mut parts, plan).await?;
    let bytes = to_bytes(body, plan.binding.body_limit())
        .await
        .map_err(|_| too_large())?;
    if let Some(argument) = &plan.binding.body {
        if !json_content_type(
            parts
                .headers
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
        ) {
            return Err(Fault::new(
                415,
                "unsupported_media_type",
                "expected application/json",
            ));
        }
        let body =
            serde_json::from_slice(&bytes).map_err(|error| Fault::invalid(error.to_string()))?;
        values.insert(argument.clone(), body);
    } else if !bytes.is_empty() {
        return Err(Fault::invalid(
            "this operation does not accept a request body",
        ));
    }
    serde_json::from_value(Value::Object(values)).map_err(|error| Fault::invalid(error.to_string()))
}

fn too_large() -> Fault {
    Fault::new(
        413,
        "body_too_large",
        "request body exceeds the binding limit",
    )
}

/// An upload operation's request: its path and query into the input, its
/// body as the upload. Refused before any byte of the body is read when its
/// media type isn't one the operation takes or it has a content coding (415),
/// or its declared length is
/// over the operation's `max_bytes` (413); a body that goes over as it's read
/// ends the upload's stream with an error, and [`UploadLimit::respond`]
/// answers 413.
pub async fn decode_upload<I: DeserializeOwned>(
    request: Request,
    plan: &HttpPlan,
) -> Result<(I, splinekit_runtime::Upload, UploadLimit), Fault> {
    let Some(binding) = plan.binding.upload.as_ref() else {
        return Err(Fault::internal());
    };
    let (mut parts, body) = request.into_parts();
    let values = url_values(&mut parts, plan).await?;
    let content_type = parts
        .headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    if !splinekit_http_contract::accepted(&binding.accept, content_type.as_deref()) {
        return Err(Fault::new(
            415,
            "unsupported_media_type",
            format!("expected one of {}", binding.accept.join(", ")),
        ));
    }
    // The file is the body as sent: a coding (gzip) would hand the handler
    // the compressed bytes and count them against the limit.
    let coded = parts
        .headers
        .get_all(header::CONTENT_ENCODING)
        .iter()
        .flat_map(|value| value.to_str().unwrap_or("?").split(','))
        // Empty list elements are no coding (RFC 9110 §5.6.1).
        .map(str::trim)
        .any(|coding| !coding.is_empty() && !coding.eq_ignore_ascii_case("identity"));
    if coded {
        return Err(Fault::new(
            415,
            "unsupported_media_type",
            "an upload is sent without a content coding (no Content-Encoding)",
        ));
    }
    let length = parts
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if length.is_some_and(|length| length > binding.max_bytes) {
        return Err(too_large());
    }
    let input = serde_json::from_value(Value::Object(values))
        .map_err(|error| Fault::invalid(error.to_string()))?;
    let limit = UploadLimit::default();
    let stream = Limited {
        inner: body.into_data_stream(),
        remaining: binding.max_bytes,
        exceeded: std::sync::Arc::clone(&limit.exceeded),
    };
    let mut upload = splinekit_runtime::Upload::stream(length, stream);
    if let Some(content_type) = content_type {
        upload = upload.with_content_type(content_type);
    }
    Ok((input, upload, limit))
}

/// Whether an upload went over its operation's limit as it was read.
#[derive(Clone, Debug, Default)]
pub struct UploadLimit {
    exceeded: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl UploadLimit {
    /// Whether the body went over the limit.
    pub fn exceeded(&self) -> bool {
        self.exceeded.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// `response`, or a 413 when the body went over the limit (whatever the
    /// handler made of its stream's error).
    pub fn respond(&self, response: Response, problem_types: Option<&str>) -> Response {
        if self.exceeded() {
            fault_response(too_large(), problem_types)
        } else {
            response
        }
    }
}

/// A body's bytes, ending with an error once more than `remaining` arrive.
struct Limited {
    inner: axum::body::BodyDataStream,
    remaining: u64,
    exceeded: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl futures_core::Stream for Limited {
    type Item = Result<bytes::Bytes, axum::BoxError>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        use std::task::Poll;
        if self.exceeded.load(std::sync::atomic::Ordering::SeqCst) {
            return Poll::Ready(None);
        }
        match std::pin::Pin::new(&mut self.inner).poll_next(cx) {
            Poll::Ready(Some(Ok(chunk))) => {
                let size = chunk.len() as u64;
                if size > self.remaining {
                    self.exceeded
                        .store(true, std::sync::atomic::Ordering::SeqCst);
                    return Poll::Ready(Some(Err(
                        "the upload is over its operation's limit".into()
                    )));
                }
                self.remaining -= size;
                Poll::Ready(Some(Ok(chunk)))
            }
            Poll::Ready(Some(Err(error))) => Poll::Ready(Some(Err(error.into()))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

/// The operation's path and query arguments, as JSON values.
async fn url_values(
    parts: &mut axum::http::request::Parts,
    plan: &HttpPlan,
) -> Result<Map<String, Value>, Fault> {
    let mut values = Map::new();
    if !plan.path_parameters.is_empty() {
        let Path(parameters) = Path::<BTreeMap<String, String>>::from_request_parts(parts, &())
            .await
            .map_err(|error| Fault::invalid(error.to_string()))?;
        for parameter in &plan.path_parameters {
            let value = parameters
                .get(&parameter.name)
                .ok_or_else(|| Fault::invalid("missing path parameter"))?;
            values.insert(
                parameter.name.clone(),
                parse_scalar(value, parameter.scalar)?,
            );
        }
    }
    let mut seen = BTreeSet::new();
    for (name, value) in url::form_urlencoded::parse(parts.uri.query().unwrap_or("").as_bytes()) {
        if !seen.insert(name.to_string()) {
            return Err(Fault::invalid(format!("duplicate query argument {name}")));
        }
        let parameter = plan
            .query_parameters
            .iter()
            .find(|parameter| parameter.name == name)
            .ok_or_else(|| Fault::invalid(format!("unknown query argument {name}")))?;
        values.insert(
            parameter.name.clone(),
            parse_scalar(&value, parameter.scalar)?,
        );
    }
    for parameter in &plan.query_parameters {
        if !parameter.optional && !values.contains_key(&parameter.name) {
            return Err(Fault::invalid(format!(
                "missing query argument {}",
                parameter.name
            )));
        }
    }
    Ok(values)
}

fn parse_scalar(value: &str, scalar: Scalar) -> Result<Value, Fault> {
    match scalar {
        Scalar::String => Ok(Value::String(value.into())),
        Scalar::Boolean => match value {
            "true" => Ok(Value::Bool(true)),
            "false" => Ok(Value::Bool(false)),
            _ => Err(Fault::invalid("expected true or false")),
        },
        Scalar::Integer { signed, bits } => {
            let number: i64 = value.parse().map_err(|_| {
                Fault::invalid(if signed {
                    "expected an integer"
                } else {
                    "expected an unsigned integer"
                })
            })?;
            let (min, max) = splinekit_schema::integer_bounds(signed, bits)
                .ok_or_else(|| Fault::invalid("unsupported integer width"))?;
            if !(min..=max).contains(&number) {
                return Err(Fault::invalid("integer outside its declared range"));
            }
            Ok(number.into())
        }
    }
}
