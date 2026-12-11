//! Explicit HTTP/JSON execution for Splinekit contracts.

#![forbid(unsafe_code)]

#[cfg(feature = "client")]
mod client;
mod compatibility;
mod errors;
#[cfg(feature = "server")]
mod extensions;
#[cfg(feature = "client")]
mod response;
#[cfg(feature = "server")]
pub mod server;
#[cfg(feature = "client")]
pub mod transport;

#[cfg(feature = "server")]
pub use axum;
#[cfg(feature = "client")]
pub use client::Client;
pub use compatibility::verify_serde;
pub use errors::{DeclaredErrors, Error, ErrorPolicy, Fault};
#[cfg(feature = "server")]
pub use extensions::{HttpExt, HttpFactoryBinding, HttpFactoryExt, HttpServiceBinding};
pub use http::StatusCode;
#[cfg(feature = "client")]
pub use reqwest;
#[cfg(feature = "client")]
pub use response::ResponsePolicy;
#[cfg(feature = "server")]
pub use server::RequestContext;
pub use splinekit_http_contract as contract;
pub use splinekit_macros::HttpError as Error;
#[cfg(feature = "client")]
pub use transport::{HttpRequest, HttpResponse, RequestBody, ReqwestTransport, Transport};

use std::fmt;

pub use splinekit_http_contract::{MAX_BODY_BYTES, PROBLEM_CONTENT_TYPE};

mod sealed {
    pub trait Unit {}
    impl Unit for () {}
}

/// A 204 operation has no success payload. Only Rust unit implements this trait;
/// aliases of () work, while nullable or custom null-encoded DTOs do not qualify.
pub trait NoContent: sealed::Unit {}
impl NoContent for () {}

#[derive(Debug)]
pub enum BuildError {
    Contract(splinekit_contract::Error),
    Binding(splinekit_http_contract::Error),
    Schema(splinekit_schema::Error),
    Configuration(String),
}

impl From<splinekit_contract::Error> for BuildError {
    fn from(value: splinekit_contract::Error) -> Self {
        Self::Contract(value)
    }
}
impl From<splinekit_http_contract::Error> for BuildError {
    fn from(value: splinekit_http_contract::Error) -> Self {
        Self::Binding(value)
    }
}
impl From<splinekit_schema::Error> for BuildError {
    fn from(value: splinekit_schema::Error) -> Self {
        Self::Schema(value)
    }
}
impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Contract(e) => e.fmt(f),
            Self::Binding(e) => e.fmt(f),
            Self::Schema(e) => e.fmt(f),
            Self::Configuration(message) => f.write_str(message),
        }
    }
}
impl std::error::Error for BuildError {}

/// A failed call. Each failure that came with a response keeps its
/// `headers` (a request id, a `Retry-After`), boxed so the error stays
/// small; [`CallError::headers`] reads them whatever the kind.
#[cfg(feature = "client")]
#[derive(Debug)]
pub enum CallError<E> {
    /// The operation refused, with one of its declared errors.
    Application {
        error: E,
        headers: Box<http::HeaderMap>,
    },
    /// A problem-details fault from the service: branch on `code`; `detail`
    /// is developer text, not for end users.
    Framework {
        fault: Fault,
        headers: Box<http::HeaderMap>,
    },
    /// An answer that isn't the service's problem details, such as a proxy's
    /// page.
    Http {
        status: u16,
        headers: Box<http::HeaderMap>,
    },
    /// The transport failed to send the request or read the response.
    Transport(tower::BoxError),
    /// A response the client can't read as the contract says.
    Protocol {
        message: String,
        headers: Box<http::HeaderMap>,
    },
    /// The arguments didn't match the operation.
    Encode(String),
}

#[cfg(feature = "client")]
impl<E> CallError<E> {
    /// The response's headers, for a failure that came with one.
    pub fn headers(&self) -> Option<&http::HeaderMap> {
        match self {
            Self::Application { headers, .. }
            | Self::Framework { headers, .. }
            | Self::Http { headers, .. }
            | Self::Protocol { headers, .. } => Some(headers),
            Self::Transport(_) | Self::Encode(_) => None,
        }
    }
}

#[cfg(feature = "client")]
impl<E: fmt::Debug> fmt::Display for CallError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Application { error, .. } => write!(f, "application error: {error:?}"),
            Self::Framework { fault, .. } => match &fault.detail {
                Some(detail) => write!(f, "{} ({}): {detail}", fault.code, fault.status),
                None => write!(f, "{} ({})", fault.code, fault.status),
            },
            Self::Http { status, .. } => write!(f, "unrecognized HTTP response: {status}"),
            Self::Transport(error) => error.fmt(f),
            Self::Protocol { message, .. } | Self::Encode(message) => f.write_str(message),
        }
    }
}
#[cfg(feature = "client")]
impl<E: fmt::Debug> std::error::Error for CallError<E> {}

#[cfg(any(feature = "client", feature = "server"))]
pub(crate) fn json_content_type(value: Option<&str>) -> bool {
    value.is_some_and(|value| {
        let value = value
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        value == "application/json"
            || (value.starts_with("application/") && value.ends_with("+json"))
    })
}
