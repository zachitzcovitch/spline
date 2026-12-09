//! A file's bytes as an operation argument: an upload.
//!
//! An operation takes at most one, as its last argument. Over HTTP it is the
//! whole request body (`#[http(…, upload = "…", max_bytes = …)]`), so the
//! other arguments travel in the path and query and the server has them
//! before the first byte. A caller builds one from bytes, a file on disk, or
//! a stream; a handler reads it once, as a stream or whole.

use std::fmt;
use std::pin::Pin;
use std::task::{Context, Poll};

use bytes::Bytes;
use futures_core::Stream;

use crate::BoxError;

/// The bytes of an upload as a handler (or a transport) reads them.
pub type ByteStream = Pin<Box<dyn Stream<Item = Result<Bytes, BoxError>> + Send>>;

enum Source {
    Bytes(Bytes),
    Stream(ByteStream),
    #[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
    Path(std::path::PathBuf),
}

/// One file's bytes, with its media type and length when they're known.
///
/// Bytes and a file on disk can be sent again (a retry, a refreshed token);
/// a stream is read once ([`Upload::try_clone`] says which).
pub struct Upload {
    source: Source,
    content_type: Option<String>,
    length: Option<u64>,
}

impl Upload {
    /// Bytes already in memory.
    pub fn bytes(bytes: impl Into<Bytes>) -> Self {
        let bytes = bytes.into();
        Self {
            length: Some(bytes.len() as u64),
            source: Source::Bytes(bytes),
            content_type: None,
        }
    }

    /// Bytes as `stream` yields them, `length` of them when known. Read once:
    /// a stream is never sent again.
    pub fn stream<S, E>(length: Option<u64>, stream: S) -> Self
    where
        S: Stream<Item = Result<Bytes, E>> + Send + 'static,
        E: Into<BoxError> + 'static,
    {
        Self {
            source: Source::Stream(Box::pin(futures_util::TryStreamExt::map_err(
                stream,
                Into::into,
            ))),
            content_type: None,
            length,
        }
    }

    /// The file at `path`, read when the upload is sent (and read again if
    /// it's sent again). Its length is the file's when it's opened.
    #[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
    pub fn path(path: impl Into<std::path::PathBuf>) -> Self {
        Self {
            source: Source::Path(path.into()),
            content_type: None,
            length: None,
        }
    }

    /// The upload with this media type (sent as its `Content-Type`).
    #[must_use]
    pub fn with_content_type(mut self, content_type: impl Into<String>) -> Self {
        self.content_type = Some(content_type.into());
        self
    }

    /// Its media type, when it has one.
    pub fn content_type(&self) -> Option<&str> {
        self.content_type.as_deref()
    }

    /// How many bytes it holds, when that's known before it's read (bytes,
    /// a stream of a stated length, or a request's `Content-Length`).
    pub fn length(&self) -> Option<u64> {
        self.length
    }

    /// How many bytes it holds before it's read: [`Upload::length`], or a
    /// file's length on disk.
    pub fn known_length(
        &self,
    ) -> impl std::future::Future<Output = std::io::Result<Option<u64>>> + Send + 'static {
        #[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
        let path = self.as_path().map(std::path::Path::to_path_buf);
        let length = self.length;
        async move {
            #[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
            if let Some(path) = path {
                return Ok(Some(tokio::fs::metadata(path).await?.len()));
            }
            Ok(length)
        }
    }

    /// The same upload again, when it can be sent again: bytes and files on
    /// disk can, a stream can't.
    pub fn try_clone(&self) -> Option<Self> {
        let source = match &self.source {
            Source::Bytes(bytes) => Source::Bytes(bytes.clone()),
            Source::Stream(_) => return None,
            #[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
            Source::Path(path) => Source::Path(path.clone()),
        };
        Some(Self {
            source,
            content_type: self.content_type.clone(),
            length: self.length,
        })
    }

    /// Its bytes in memory, when that's how it was made (a transport sends
    /// them as they are).
    pub fn as_bytes(&self) -> Option<&Bytes> {
        match &self.source {
            Source::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }

    /// The file it was made from, when it was made from one.
    #[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
    pub fn as_path(&self) -> Option<&std::path::Path> {
        match &self.source {
            Source::Path(path) => Some(path),
            _ => None,
        }
    }

    /// Its bytes as a stream, read once.
    pub fn into_stream(self) -> ByteStream {
        match self.source {
            Source::Bytes(bytes) => Box::pin(Once(Some(bytes))),
            Source::Stream(stream) => stream,
            #[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
            Source::Path(path) => Box::pin(file::read(path)),
        }
    }

    /// All its bytes, read into memory. An error is the stream's: for a
    /// request's upload, one that went over its operation's limit or was cut
    /// short.
    pub async fn into_bytes(self) -> Result<Bytes, BoxError> {
        if let Source::Bytes(bytes) = self.source {
            return Ok(bytes);
        }
        let mut stream = self.into_stream();
        let mut read = Vec::new();
        while let Some(chunk) = std::future::poll_fn(|cx| stream.as_mut().poll_next(cx)).await {
            read.extend_from_slice(&chunk?);
        }
        Ok(Bytes::from(read))
    }
}

impl Default for Upload {
    /// No bytes.
    fn default() -> Self {
        Self::bytes(Bytes::new())
    }
}

impl fmt::Debug for Upload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let source = match &self.source {
            Source::Bytes(_) => "bytes",
            Source::Stream(_) => "stream",
            #[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
            Source::Path(_) => "path",
        };
        f.debug_struct("Upload")
            .field("source", &source)
            .field("content_type", &self.content_type)
            .field("length", &self.length)
            .finish()
    }
}

/// One chunk, then the end.
struct Once(Option<Bytes>);

impl Stream for Once {
    type Item = Result<Bytes, BoxError>;

    fn poll_next(mut self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Poll::Ready(self.0.take().filter(|bytes| !bytes.is_empty()).map(Ok))
    }
}

#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
mod file {
    use super::*;

    /// The file at `path`, in chunks, opened when first polled.
    pub(super) fn read(
        path: std::path::PathBuf,
    ) -> impl Stream<Item = Result<Bytes, BoxError>> + Send {
        futures_util::stream::unfold(
            (Some(path), None::<tokio::fs::File>),
            |(path, file)| async move {
                use tokio::io::AsyncReadExt;
                let mut file = match file {
                    Some(file) => file,
                    None => match tokio::fs::File::open(path.as_ref()?).await {
                        Ok(file) => file,
                        Err(error) => return Some((Err(error.into()), (None, None))),
                    },
                };
                let mut buffer = vec![0; 64 * 1024];
                match file.read(&mut buffer).await {
                    Ok(0) => None,
                    Ok(read) => {
                        buffer.truncate(read);
                        Some((Ok(Bytes::from(buffer)), (None, Some(file))))
                    }
                    Err(error) => Some((Err(error.into()), (None, None))),
                }
            },
        )
    }
}
