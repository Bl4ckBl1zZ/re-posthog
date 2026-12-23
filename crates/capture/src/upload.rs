//! Receives bodies that are not events, with the same limits for memory and time.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, header};

use crate::body::{self, BodyError, Encoding, Unpacked};
use crate::intake::{Hold, Intake, Place, Settings};
use crate::store;

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Bytes of a body as it was sent.
    pub sent: usize,
    /// After decompression.
    pub decoded: usize,
    /// Memory that the work needs, as a multiple of the decoded body, with that body.
    pub copies: usize,
    /// Memory that reading this body takes besides the copies.
    pub parsed: fn(&[u8]) -> usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UploadError {
    /// Larger than this many bytes. Trying again does not help.
    TooLarge(usize),
    /// Try again later.
    Busy,
    /// The client can do nothing but fix it.
    Broken(&'static str),
}

impl From<BodyError> for UploadError {
    fn from(error: BodyError) -> Self {
        match error {
            BodyError::TooLarge(limit) => Self::TooLarge(limit),
            BodyError::Busy | BodyError::Stalled(_) => Self::Busy,
            BodyError::Closed => Self::Broken("the body ended early"),
            BodyError::Corrupt => Self::Broken("the compressed data is damaged"),
        }
    }
}

/// Memory that is given back when this is dropped.
pub struct Memory {
    _hold: Hold,
    _place: Option<Place>,
}

/// A budget of its own, so that these uploads never keep events out.
pub struct Uploads(Arc<Intake>);

impl Uploads {
    pub fn new(settings: Settings) -> Self {
        Self(Arc::new(Intake::new(settings)))
    }

    /// Reads and unpacks a body, and runs `work` with it where it does not block others.
    /// Keep the [`Memory`] for as long as something made from the body.
    pub async fn read<T: Send + 'static>(
        &self,
        headers: &HeaderMap,
        query: Option<&str>,
        body: Body,
        limits: Limits,
        work: impl FnOnce(&[u8]) -> T + Send + 'static,
    ) -> Result<(T, Memory), UploadError> {
        let received = body::receive(&self.0, body, limits.sent).await?;
        let encoding = encoding(headers, query, received.buffer.as_slice())?;
        let unpacked = body::unpack(encoding, received.buffer)?;
        let need = match &unpacked {
            Unpacked::Now(_) => None,
            Unpacked::Later { size, .. } => Some(size.saturating_mul(limits.copies)),
        };
        let done = store::compute(&self.0, need, move || {
            let text = match unpacked {
                Unpacked::Now(text) => text,
                Unpacked::Later { body, .. } => body::decompress(encoding, &body, limits.decoded)?,
            };
            let mut hold = text.hold().another();
            let more = text.as_slice().len() * limits.copies.saturating_sub(1);
            // Before it is read: small values take many times the memory of their text.
            let parsed = (limits.parsed)(text.as_slice());
            hold.grow(more + parsed).map_err(BodyError::from)?;
            let result = work(text.as_slice());
            hold.shrink_to(more);
            Ok::<_, BodyError>((result, hold))
        });
        let (result, hold) = done.await.ok_or(UploadError::Busy)??;
        let memory = Memory {
            _hold: hold,
            _place: received.place,
        };
        Ok((result, memory))
    }
}

/// posthog-js says it in the address, others in the header, and some not at all.
fn encoding(
    headers: &HeaderMap,
    query: Option<&str>,
    body: &[u8],
) -> Result<Encoding, UploadError> {
    if body.starts_with(&[0x1f, 0x8b]) {
        return Ok(Encoding::Gzip);
    }
    let header = headers.get(header::CONTENT_ENCODING);
    let name = header.and_then(|name| name.to_str().ok()).unwrap_or("");
    let gzip = |pair: &str| matches!(pair, "compression=gzip" | "compression=gzip-js");
    match name.trim().to_ascii_lowercase().as_str() {
        "" | "identity" if query.is_some_and(|query| query.split('&').any(gzip)) => {
            Ok(Encoding::Gzip)
        }
        "" | "identity" => Ok(Encoding::Identity),
        // It was unpacked on the way, or it is not gzip: the decoder will tell.
        "gzip" | "x-gzip" => Ok(Encoding::Gzip),
        "deflate" => Ok(Encoding::Deflate),
        "br" => Ok(Encoding::Brotli),
        "zstd" => Ok(Encoding::Zstd),
        _ => Err(UploadError::Broken("unknown content-encoding")),
    }
}
