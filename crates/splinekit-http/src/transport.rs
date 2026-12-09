//! How the generated client sends a request.
//!
//! The client builds an [`HttpRequest`] and reads an [`HttpResponse`]; a
//! [`Transport`] moves bytes between them. The default is
//! [`ReqwestTransport`]. Any `tower::Service` with these types works, so an
//! application adds authentication, token refresh, retries or timeouts as
//! Tower layers around it.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use bytes::Bytes;
use tower::{BoxError, Service, ServiceExt};

/// A request as the client sends it. A JSON body (or none) is [`Bytes`], so a
/// layer can re-send it (after refreshing a token, say) without copying; an
/// upload's can be sent again only when [`RequestBody::try_clone`] says so.
pub type HttpRequest = http::Request<RequestBody>;

/// A request's body.
#[derive(Debug)]
pub enum RequestBody {
    /// JSON, or nothing: sent again as it is.
    Bytes(Bytes),
    /// An upload operation's file (bytes and files on disk can be sent
    /// again; a stream can't).
    Upload(splinekit_runtime::Upload),
}

impl RequestBody {
    /// The same body again, when it can be sent again.
    pub fn try_clone(&self) -> Option<Self> {
        match self {
            Self::Bytes(bytes) => Some(Self::Bytes(bytes.clone())),
            Self::Upload(upload) => upload.try_clone().map(Self::Upload),
        }
    }

    /// Its bytes, when they're in memory (any JSON body; an upload made from
    /// bytes).
    pub fn as_bytes(&self) -> Option<&Bytes> {
        match self {
            Self::Bytes(bytes) => Some(bytes),
            Self::Upload(upload) => upload.as_bytes(),
        }
    }
}

impl From<Bytes> for RequestBody {
    fn from(bytes: Bytes) -> Self {
        Self::Bytes(bytes)
    }
}

/// A request's body as the server's, for a transport that hands requests to a
/// router in the same process (tests, an embedded server).
#[cfg(feature = "server")]
impl From<RequestBody> for axum::body::Body {
    fn from(body: RequestBody) -> Self {
        match body {
            RequestBody::Bytes(bytes) => Self::from(bytes),
            RequestBody::Upload(upload) => Self::from_stream(upload.into_stream()),
        }
    }
}
/// A response with its whole body read.
pub type HttpResponse = http::Response<Bytes>;

/// `Send` on native targets, nothing on wasm32, where browser futures and
/// clients aren't `Send`.
#[cfg(not(target_arch = "wasm32"))]
pub trait MaybeSend: Send {}
#[cfg(not(target_arch = "wasm32"))]
impl<T: Send + ?Sized> MaybeSend for T {}
#[cfg(target_arch = "wasm32")]
pub trait MaybeSend {}
#[cfg(target_arch = "wasm32")]
impl<T: ?Sized> MaybeSend for T {}

/// `Sync` on native targets, nothing on wasm32.
#[cfg(not(target_arch = "wasm32"))]
pub trait MaybeSync: Sync {}
#[cfg(not(target_arch = "wasm32"))]
impl<T: Sync + ?Sized> MaybeSync for T {}
#[cfg(target_arch = "wasm32")]
pub trait MaybeSync {}
#[cfg(target_arch = "wasm32")]
impl<T: ?Sized> MaybeSync for T {}

/// A Tower service that sends one request. Implemented for every suitable
/// service; name it in bounds rather than implementing it.
pub trait Transport:
    Service<
        HttpRequest,
        Response = HttpResponse,
        Error: Into<BoxError>,
        Future: MaybeSend + 'static,
    > + Clone
    + MaybeSend
    + MaybeSync
    + 'static
{
}
impl<T> Transport for T where
    T: Service<
            HttpRequest,
            Response = HttpResponse,
            Error: Into<BoxError>,
            Future: MaybeSend + 'static,
        > + Clone
        + MaybeSend
        + MaybeSync
        + 'static
{
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) type SendFuture =
    Pin<Box<dyn Future<Output = Result<HttpResponse, BoxError>> + Send + 'static>>;
#[cfg(target_arch = "wasm32")]
pub(crate) type SendFuture =
    Pin<Box<dyn Future<Output = Result<HttpResponse, BoxError>> + 'static>>;

/// The client's type-erased transport, cheap to clone.
pub(crate) trait Erased: MaybeSend + MaybeSync {
    fn send(&self, request: HttpRequest) -> SendFuture;
}

struct Erase<T>(T);

impl<T: Transport> Erased for Erase<T> {
    fn send(&self, request: HttpRequest) -> SendFuture {
        // Tower services are called on a clone that was driven to readiness.
        let service = self.0.clone();
        Box::pin(async move {
            let mut service = service;
            let ready = service.ready().await.map_err(Into::into)?;
            ready.call(request).await.map_err(Into::into)
        })
    }
}

pub(crate) fn erase<T: Transport>(transport: T) -> Arc<dyn Erased> {
    Arc::new(Erase(transport))
}

/// The default transport: a `reqwest::Client`. On wasm32 it uses the
/// browser's `fetch`.
#[derive(Clone, Debug)]
pub struct ReqwestTransport {
    client: reqwest::Client,
}

impl ReqwestTransport {
    pub fn new(client: reqwest::Client) -> Self {
        Self { client }
    }
}

impl Service<HttpRequest> for ReqwestTransport {
    type Response = HttpResponse;
    type Error = BoxError;
    type Future = ReqwestFuture;

    fn poll_ready(&mut self, _: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: HttpRequest) -> Self::Future {
        let client = self.client.clone();
        Box::pin(async move {
            let (parts, body) = request.into_parts();
            let mut headers = parts.headers;
            let body = match body {
                RequestBody::Bytes(bytes) => reqwest::Body::from(bytes),
                RequestBody::Upload(upload) => upload_body(upload, &mut headers).await?,
            };
            let response = client
                .request(parts.method, parts.uri.to_string())
                .headers(headers)
                .body(body)
                .send()
                .await?;
            let status = response.status();
            let headers = response.headers().clone();
            let body = response.bytes().await?;
            let mut out = http::Response::new(body);
            *out.status_mut() = status;
            *out.headers_mut() = headers;
            Ok(out)
        })
    }
}

/// An upload as reqwest's body: bytes as they are; a file or a stream
/// streamed, with its `Content-Length` when known (so the server can refuse
/// one that's too large before it's sent).
#[cfg(not(target_arch = "wasm32"))]
async fn upload_body(
    upload: splinekit_runtime::Upload,
    headers: &mut http::HeaderMap,
) -> Result<reqwest::Body, BoxError> {
    if let Some(bytes) = upload.as_bytes() {
        return Ok(reqwest::Body::from(bytes.clone()));
    }
    let Some(length) = upload.known_length().await? else {
        return Ok(reqwest::Body::wrap_stream(upload.into_stream()));
    };
    headers.insert(
        http::header::CONTENT_LENGTH,
        http::HeaderValue::from(length),
    );
    // Held to the length it states: past it the connection would quietly
    // cut the file off and send it as if whole.
    Ok(reqwest::Body::wrap_stream(Stated {
        inner: upload.into_stream(),
        remaining: length,
    }))
}

/// An upload's bytes held to the length the request states: more fails the
/// request before the extra bytes go out, and fewer fails it at the end.
#[cfg(not(target_arch = "wasm32"))]
struct Stated {
    inner: splinekit_runtime::ByteStream,
    remaining: u64,
}

#[cfg(not(target_arch = "wasm32"))]
impl futures_core::Stream for Stated {
    type Item = Result<bytes::Bytes, BoxError>;

    fn poll_next(
        mut self: Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        use std::task::Poll;
        match self.inner.as_mut().poll_next(cx) {
            Poll::Ready(Some(Ok(chunk))) => {
                let size = chunk.len() as u64;
                if size > self.remaining {
                    self.remaining = 0;
                    return Poll::Ready(Some(Err(
                        "the upload sent more bytes than the length it stated".into(),
                    )));
                }
                self.remaining -= size;
                Poll::Ready(Some(Ok(chunk)))
            }
            Poll::Ready(None) if self.remaining > 0 => {
                let missing = self.remaining;
                self.remaining = 0;
                Poll::Ready(Some(Err(format!(
                    "the upload ended {missing} bytes short of the length it stated"
                )
                .into())))
            }
            other => other,
        }
    }
}

/// wasm32's fetch takes an upload's bytes (not a file or a stream).
#[cfg(target_arch = "wasm32")]
async fn upload_body(
    upload: splinekit_runtime::Upload,
    _: &mut http::HeaderMap,
) -> Result<reqwest::Body, BoxError> {
    match upload.as_bytes() {
        Some(bytes) => Ok(reqwest::Body::from(bytes.clone())),
        None => Err("on wasm32 an upload is sent from bytes (Upload::bytes)".into()),
    }
}

/// [`ReqwestTransport`]'s future: `Send` except on wasm32.
#[cfg(not(target_arch = "wasm32"))]
pub type ReqwestFuture =
    Pin<Box<dyn Future<Output = Result<HttpResponse, BoxError>> + Send + 'static>>;
/// [`ReqwestTransport`]'s future: `Send` except on wasm32.
#[cfg(target_arch = "wasm32")]
pub type ReqwestFuture = Pin<Box<dyn Future<Output = Result<HttpResponse, BoxError>> + 'static>>;
