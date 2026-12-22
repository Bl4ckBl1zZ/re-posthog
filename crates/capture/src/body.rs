//! Reads a request body and decompresses it on the way, so that a compressed body
//! is never in memory as a whole. All buffers count against the budget.

use std::io::{self, Write};
use std::time::Duration;

use axum::body::{Body, BodyDataStream, HttpBody as _};
use flate2::write::GzDecoder;
use flate2::{Decompress, FlushDecompress, Status};
use futures::StreamExt as _;
use tokio::time::{Instant, timeout, timeout_at};
use zstd::stream::raw::{DParameter, InBuffer, Operation as _, OutBuffer};

use crate::intake::{Hold, INLINE_BYTES, Intake, Place, Refused};

/// Enough to recognise a format and the memory that it needs.
const HEAD_BYTES: usize = 18;

/// Time for reading the rest of a body that was refused. Without that, the client
/// often gets a connection reset instead of the answer.
const DRAIN: Duration = Duration::from_secs(5);

/// How long a body that is still arriving keeps its [`Place`]. A slow client then
/// goes on without one: it must not keep others out by what it only announced.
const PLACE_TIME: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyError {
    /// Larger than this many bytes, before or after decompression.
    TooLarge(usize),
    Busy,
    /// The client stopped sending after this many bytes.
    Stalled(usize),
    Closed,
    Corrupt,
}

impl From<Refused> for BodyError {
    fn from(refused: Refused) -> Self {
        match refused {
            Refused::Busy => Self::Busy,
            Refused::Never(bytes) => Self::TooLarge(bytes),
        }
    }
}

/// Bytes with a limit, counted against the budget by capacity.
pub struct Buffer {
    data: Vec<u8>,
    hold: Hold,
    limit: usize,
    refused: Option<BodyError>,
}

impl Buffer {
    pub fn new(hold: Hold, limit: usize) -> Self {
        Self {
            data: Vec::new(),
            hold,
            limit,
            refused: None,
        }
    }

    pub fn reserve(&mut self, more: usize) -> Result<(), BodyError> {
        let needed = self.data.len().saturating_add(more);
        if needed > self.limit {
            return Err(BodyError::TooLarge(self.limit));
        }
        let capacity = self.data.capacity();
        if needed > capacity {
            let doubled = (capacity * 2).clamp(needed.min(4096), self.limit);
            let wanted = doubled.max(needed);
            self.hold.grow(wanted - capacity)?;
            self.data.reserve_exact(wanted - self.data.len());
        }
        Ok(())
    }

    pub fn push(&mut self, bytes: &[u8]) -> Result<(), BodyError> {
        self.reserve(bytes.len())?;
        self.data.extend_from_slice(bytes);
        Ok(())
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.data
    }

    /// For writers that need a `Vec`. Reserve first and stay within that.
    pub fn vec(&mut self) -> &mut Vec<u8> {
        &mut self.data
    }

    /// An empty buffer on the same budget.
    pub fn another(&self, limit: usize) -> Self {
        Self::new(self.hold.another(), limit)
    }

    pub fn hold(&self) -> &Hold {
        &self.hold
    }
}

impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.push(bytes).map_err(|error| {
            self.refused = Some(error);
            io::Error::other("refused")
        })?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Identity,
    Gzip,
    /// With or without a zlib header.
    Deflate,
    Brotli,
    Zstd,
}

/// Takes compressed bytes in pieces. What follows the end of the compressed data is
/// ignored.
pub enum Decoder {
    Identity(Buffer),
    Gzip(Box<GzDecoder<Buffer>>),
    Deflate(Box<Decompress>, Buffer),
    Brotli(Box<brotli::DecompressorWriter<Buffer>>),
    Zstd(zstd::stream::raw::Decoder<'static>, Buffer),
    Done(Buffer),
}

impl Decoder {
    /// `head` is the start of the data, or all of it if it is short.
    pub fn new(encoding: Encoding, head: &[u8], mut output: Buffer) -> Result<Self, BodyError> {
        Ok(match encoding {
            Encoding::Identity => Self::Identity(output),
            Encoding::Gzip => {
                output.hold.grow(64 * 1024)?;
                Self::Gzip(Box::new(GzDecoder::new(output)))
            }
            Encoding::Deflate => {
                output.hold.grow(64 * 1024)?;
                let zlib = head.first() == Some(&0x78);
                Self::Deflate(Box::new(Decompress::new(zlib)), output)
            }
            Encoding::Brotli => {
                output.hold.grow(1 << brotli_window_log(head))?;
                let writer = brotli::DecompressorWriter::new(output, 32 * 1024);
                Self::Brotli(Box::new(writer))
            }
            Encoding::Zstd => {
                let window = zstd_window(head).ok_or(BodyError::Corrupt)?;
                let log = window.next_power_of_two().ilog2().max(10);
                if log > 27 {
                    return Err(BodyError::Corrupt);
                }
                output.hold.grow((1 << log) + 256 * 1024)?;
                let corrupt = |_| BodyError::Corrupt;
                let mut decoder = zstd::stream::raw::Decoder::new().map_err(corrupt)?;
                let limit = DParameter::WindowLogMax(log);
                decoder.set_parameter(limit).map_err(corrupt)?;
                Self::Zstd(decoder, output)
            }
        })
    }

    pub fn push(&mut self, mut input: &[u8]) -> Result<(), BodyError> {
        let mut block = [0; 16 * 1024];
        while !input.is_empty() {
            let (read, done) = match self {
                Self::Done(_) => return Ok(()),
                Self::Identity(output) => return output.push(input),
                Self::Gzip(decoder) => match decoder.write(input) {
                    Ok(read) => (read, read == 0),
                    Err(_) => return Err(decoder.get_ref().refused.unwrap_or(BodyError::Corrupt)),
                },
                Self::Brotli(decoder) => match decoder.write(input) {
                    Ok(read) => (read, read == 0),
                    Err(_) => return Err(decoder.get_ref().refused.unwrap_or(BodyError::Corrupt)),
                },
                Self::Deflate(decoder, output) => {
                    let (before_in, before_out) = (decoder.total_in(), decoder.total_out());
                    let status = decoder
                        .decompress(input, &mut block, FlushDecompress::None)
                        .map_err(|_| BodyError::Corrupt)?;
                    let read = (decoder.total_in() - before_in) as usize;
                    let written = (decoder.total_out() - before_out) as usize;
                    output.push(&block[..written])?;
                    let done = status == Status::StreamEnd;
                    if read + written == 0 && !done {
                        return Err(BodyError::Corrupt);
                    }
                    (read, done)
                }
                Self::Zstd(decoder, output) => {
                    let (read, written, hint) = zstd_step(decoder, input, &mut block)?;
                    output.push(&block[..written])?;
                    if read + written == 0 && hint != 0 {
                        return Err(BodyError::Corrupt);
                    }
                    (read, hint == 0)
                }
            };
            if done {
                self.end()?;
                return Ok(());
            }
            input = &input[read..];
        }
        Ok(())
    }

    /// The data has ended: checks that it is complete.
    pub fn finish(mut self) -> Result<Buffer, BodyError> {
        let mut block = [0; 16 * 1024];
        // The last output can still be inside the decoder.
        match &mut self {
            Self::Deflate(decoder, output) => loop {
                let before = decoder.total_out();
                let status = decoder
                    .decompress(&[], &mut block, FlushDecompress::None)
                    .map_err(|_| BodyError::Corrupt)?;
                let written = (decoder.total_out() - before) as usize;
                output.push(&block[..written])?;
                match status {
                    Status::StreamEnd => break,
                    _ if written == 0 => return Err(BodyError::Corrupt),
                    _ => {}
                }
            },
            Self::Zstd(decoder, output) => loop {
                let (_, written, hint) = zstd_step(decoder, &[], &mut block)?;
                output.push(&block[..written])?;
                match hint {
                    0 => break,
                    _ if written == 0 => return Err(BodyError::Corrupt),
                    _ => {}
                }
            },
            _ => {}
        }
        self.end()?;
        match self {
            Self::Done(output) => Ok(output),
            _ => Err(BodyError::Corrupt),
        }
    }

    /// Checks and removes the decoder, and gives back its memory.
    fn end(&mut self) -> Result<(), BodyError> {
        let empty = match self {
            Self::Identity(output) | Self::Deflate(_, output) | Self::Zstd(_, output) => {
                output.another(0)
            }
            Self::Gzip(decoder) => {
                if decoder.try_finish().is_err() {
                    return Err(decoder.get_ref().refused.unwrap_or(BodyError::Corrupt));
                }
                decoder.get_ref().another(0)
            }
            Self::Brotli(decoder) => {
                if decoder.close().is_err() {
                    return Err(decoder.get_ref().refused.unwrap_or(BodyError::Corrupt));
                }
                decoder.get_ref().another(0)
            }
            Self::Done(_) => return Ok(()),
        };
        let mut output = match std::mem::replace(self, Self::Done(empty)) {
            Self::Identity(o) | Self::Deflate(_, o) | Self::Zstd(_, o) | Self::Done(o) => o,
            Self::Gzip(decoder) => decoder.finish().map_err(|_| BodyError::Corrupt)?,
            Self::Brotli(decoder) => decoder.into_inner().map_err(|_| BodyError::Corrupt)?,
        };
        output.hold.shrink_to(output.data.capacity());
        *self = Self::Done(output);
        Ok(())
    }
}

/// Bytes read, bytes written, and 0 at the end of a frame.
fn zstd_step(
    decoder: &mut zstd::stream::raw::Decoder<'static>,
    input: &[u8],
    block: &mut [u8],
) -> Result<(usize, usize, usize), BodyError> {
    let mut input = InBuffer::around(input);
    let mut output = OutBuffer::around(block);
    let hint = decoder
        .run(&mut input, &mut output)
        .map_err(|_| BodyError::Corrupt)?;
    Ok((input.pos(), output.pos(), hint))
}

/// Size of the window, which the decoder allocates before it reads any data
/// (RFC 8878, 3.1.1.1).
fn zstd_window(head: &[u8]) -> Option<u64> {
    let (magic, rest) = head.split_first_chunk::<4>()?;
    let (&descriptor, rest) = rest.split_first()?;
    if *magic != [0x28, 0xb5, 0x2f, 0xfd] {
        return None;
    }
    if descriptor & 0x20 == 0 {
        let window = *rest.first()?;
        let base = 1_u64 << (10 + (window >> 3));
        return Some(base + base / 8 * u64::from(window & 7));
    }
    let dictionary = [0, 1, 2, 4][usize::from(descriptor & 3)];
    let size = [1, 2, 4, 8][usize::from(descriptor >> 6)];
    let mut number = [0; 8];
    number[..size].copy_from_slice(rest.get(dictionary..dictionary + size)?);
    let offset = if size == 2 { 256 } else { 0 };
    // A decoder needs no larger window than the largest that we allow.
    let content = u64::from_le_bytes(number).saturating_add(offset);
    Some(content.min(1 << 27))
}

/// RFC 7932, 9.1.
fn brotli_window_log(head: &[u8]) -> u32 {
    let bits = u32::from(head.first().copied().unwrap_or(0));
    match (bits & 1, bits >> 1 & 7, bits >> 4 & 7) {
        (0, ..) => 16,
        (_, 0, 0) => 17,
        (_, 0, n) => 8 + n,
        (_, n, _) => 17 + n,
    }
}

pub struct Received {
    pub buffer: Buffer,
    /// The body was gzip, and is decompressed.
    pub gunzipped: bool,
    /// Only for large bodies that arrived fast. Keep it until the request is done.
    pub place: Option<Place>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Is(Encoding),
    /// Gzip if it starts like gzip.
    Detect,
}

/// Reads the whole body. `sent` limits the bytes on the wire, `decoded` those after
/// decompression.
pub async fn receive(
    intake: &Intake,
    body: Body,
    format: Format,
    sent: usize,
    decoded: usize,
) -> Result<Received, BodyError> {
    let announced = body.size_hint().lower();
    let mut stream = body.into_data_stream();
    let result = match usize::try_from(announced) {
        Ok(announced) if announced <= sent => match intake.admit() {
            Ok(hold) => {
                let limits = Limits {
                    announced,
                    sent,
                    decoded,
                };
                read(intake, hold, &mut stream, format, limits).await
            }
            Err(refused) => Err(refused.into()),
        },
        _ => Err(BodyError::TooLarge(sent)),
    };
    if let Err(BodyError::TooLarge(_) | BodyError::Busy | BodyError::Corrupt) = result {
        drain(&mut stream, sent).await;
    }
    result
}

/// Reads the body of a request that is refused for another reason, for the same
/// purpose as [`DRAIN`].
pub async fn discard(body: Body, sent: usize) {
    drain(&mut body.into_data_stream(), sent).await;
}

struct Limits {
    announced: usize,
    sent: usize,
    decoded: usize,
}

async fn read(
    intake: &Intake,
    hold: Hold,
    stream: &mut BodyDataStream,
    format: Format,
    limits: Limits,
) -> Result<Received, BodyError> {
    let Limits {
        announced,
        sent,
        decoded,
    } = limits;
    let start = |head: &[u8], hold: Hold| {
        let encoding = match format {
            Format::Is(encoding) => encoding,
            Format::Detect if head.starts_with(&[0x1f, 0x8b]) => Encoding::Gzip,
            Format::Detect => Encoding::Identity,
        };
        let gunzipped = encoding == Encoding::Gzip;
        // Without compression this limits the wire size, which is checked anyway.
        Ok::<_, BodyError>((
            Decoder::new(encoding, head, Buffer::new(hold, decoded))?,
            gunzipped,
        ))
    };

    let started = Instant::now();
    let deadline = started + intake.settings.body_timeout;
    let mut last = started;
    let mut place = None;
    let mut total = 0;
    let mut head = Vec::new();
    let mut waiting = Some(hold);
    let mut decoder = None;
    loop {
        let mut until = deadline.min(last + intake.settings.idle_timeout);
        if place.is_some() {
            until = until.min(started + PLACE_TIME);
        }
        let chunk = match timeout_at(until, stream.next()).await {
            Ok(Some(chunk)) => chunk.map_err(|_| BodyError::Closed)?,
            Ok(None) => break,
            // Only the place has timed out.
            Err(_) if place.take().is_some() => continue,
            Err(_) => return Err(BodyError::Stalled(total)),
        };
        last = Instant::now();
        let before = total;
        total += chunk.len();
        if total > sent {
            return Err(BodyError::TooLarge(sent));
        }
        if before <= INLINE_BYTES && total > INLINE_BYTES && started.elapsed() < PLACE_TIME {
            place = Some(intake.budget.place(announced.max(total))?);
        }
        match (&mut decoder, waiting.take()) {
            (Some((decoder, _)), _) => Decoder::push(decoder, &chunk)?,
            (None, Some(hold)) if head.len() + chunk.len() < HEAD_BYTES => {
                head.extend_from_slice(&chunk);
                waiting = Some(hold);
            }
            (None, Some(hold)) => {
                let seen = [&head[..], &chunk[..chunk.len().min(HEAD_BYTES)]].concat();
                let (mut new, gunzipped) = start(&seen, hold)?;
                new.push(&head)?;
                new.push(&chunk)?;
                decoder = Some((new, gunzipped));
            }
            (None, None) => return Err(BodyError::Closed),
        }
    }
    let (decoder, gunzipped) = match (decoder, waiting) {
        (Some(started), _) => started,
        (None, Some(hold)) if head.is_empty() => (Decoder::Done(Buffer::new(hold, decoded)), false),
        (None, Some(hold)) => {
            let (mut new, gunzipped) = start(&head, hold)?;
            new.push(&head)?;
            (new, gunzipped)
        }
        (None, None) => return Err(BodyError::Closed),
    };
    let buffer = decoder.finish()?;
    Ok(Received {
        buffer,
        gunzipped,
        place,
    })
}

async fn drain(stream: &mut BodyDataStream, mut bytes: usize) {
    let rest = async {
        while let Some(Ok(chunk)) = stream.next().await {
            bytes = match bytes.checked_sub(chunk.len()) {
                Some(left) => left,
                None => break,
            };
        }
    };
    let _ = timeout(DRAIN, rest).await;
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use proptest::prelude::*;

    use super::*;
    use crate::intake::Budget;

    const ENCODINGS: [Encoding; 5] = [
        Encoding::Identity,
        Encoding::Gzip,
        Encoding::Deflate,
        Encoding::Brotli,
        Encoding::Zstd,
    ];

    fn encode(encoding: Encoding, data: &[u8]) -> Vec<u8> {
        let level = flate2::Compression::default();
        match encoding {
            Encoding::Identity => data.to_vec(),
            Encoding::Gzip => {
                let mut encoder = flate2::write::GzEncoder::new(Vec::new(), level);
                encoder.write_all(data).unwrap();
                encoder.finish().unwrap()
            }
            Encoding::Deflate => {
                let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), level);
                encoder.write_all(data).unwrap();
                encoder.finish().unwrap()
            }
            Encoding::Brotli => {
                let mut encoder = brotli::CompressorWriter::new(Vec::new(), 4096, 5, 22);
                encoder.write_all(data).unwrap();
                encoder.into_inner()
            }
            Encoding::Zstd => zstd::encode_all(data, 3).unwrap(),
        }
    }

    /// Decodes in pieces of this size.
    fn decode(
        encoding: Encoding,
        data: &[u8],
        piece: usize,
        limit: usize,
    ) -> Result<Vec<u8>, BodyError> {
        let budget = Arc::new(Budget::new(64 << 20));
        let result = (|| {
            let head = &data[..data.len().min(HEAD_BYTES)];
            let output = Buffer::new(budget.hold(0)?, limit);
            let mut decoder = Decoder::new(encoding, head, output)?;
            for piece in data.chunks(piece) {
                decoder.push(piece)?;
            }
            let output = decoder.finish()?;
            assert_eq!(budget.used(), output.data.capacity());
            assert!(output.data.capacity() <= limit);
            Ok(output.data.clone())
        })();
        assert_eq!(budget.used(), 0, "everything is given back");
        result
    }

    #[test]
    fn raw_deflate_and_what_follows_the_data() {
        let mut encoder = flate2::write::DeflateEncoder::new(Vec::new(), Default::default());
        encoder.write_all(b"[1]").unwrap();
        let raw = encoder.finish().unwrap();
        assert_eq!(decode(Encoding::Deflate, &raw, 9, 99).unwrap(), b"[1]");
        for encoding in [Encoding::Gzip, Encoding::Deflate, Encoding::Zstd] {
            let mut data = encode(encoding, b"[1]");
            data.extend_from_slice(b"more");
            assert_eq!(
                decode(encoding, &data, 1, 99).unwrap(),
                b"[1]",
                "{encoding:?}"
            );
        }
    }

    #[test]
    fn a_large_window_is_counted() {
        // A frame header that asks for a window of 128 MiB, and nothing else.
        let head = [0x28, 0xb5, 0x2f, 0xfd, 0x00, 17 << 3];
        let result = decode(Encoding::Zstd, &head, 6, 99);
        assert_eq!(result, Err(BodyError::TooLarge(48 << 20)));
        let head = [0x28, 0xb5, 0x2f, 0xfd, 0x00, 0xff];
        assert_eq!(
            decode(Encoding::Zstd, &head, 6, 99),
            Err(BodyError::Corrupt)
        );
    }

    proptest! {
        #[test]
        fn decoding_reverses_encoding(
            data in prop::collection::vec(0..4_u8, 0..60_000),
            piece in 1..5000_usize,
            cut in 1..20_usize,
        ) {
            for encoding in ENCODINGS {
                let sent = encode(encoding, &data);
                let limit = data.len().max(1);
                prop_assert_eq!(&decode(encoding, &sent, piece, limit), &Ok(data.clone()));
                if data.len() > 1 {
                    let small = decode(encoding, &sent, piece, data.len() - 1);
                    prop_assert_eq!(small, Err(BodyError::TooLarge(data.len() - 1)));
                }
                if encoding != Encoding::Identity {
                    let short = &sent[..sent.len().saturating_sub(cut)];
                    prop_assert!(decode(encoding, short, piece, limit).is_err(), "{:?}", encoding);
                }
            }
        }

        #[test]
        fn garbage_does_no_harm(
            mut data in prop::collection::vec(any::<u8>(), 0..2000),
            keep in 0..60_usize,
            piece in 1..2000_usize,
        ) {
            for encoding in ENCODINGS {
                // Starts like real data, so that it gets past the header.
                let real = encode(encoding, &[b'a'; 3000]);
                let keep = keep.min(real.len()).min(data.len());
                data[..keep].copy_from_slice(&real[..keep]);
                if let Ok(output) = decode(encoding, &data, piece, 10_000) {
                    prop_assert!(output.len() <= 10_000);
                }
            }
        }
    }
}
