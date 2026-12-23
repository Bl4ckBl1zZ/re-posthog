//! Reads and decompresses request bodies. They stay compressed until the request gets
//! its turn. All buffers count against the budget.

use std::io::{self, Write};
use std::time::Duration;

use axum::body::{Body, BodyDataStream, HttpBody as _};
use flate2::write::GzDecoder;
use flate2::{Decompress, FlushDecompress, Status};
use futures::StreamExt as _;
use tokio::time::{Instant, timeout, timeout_at};
use zstd::stream::raw::{DParameter, InBuffer, Operation as _, OutBuffer};

use crate::arriving::{Busy, LOOK, Pace, TINY_TIME};
use crate::intake::{Hold, INLINE_BYTES, Intake, Place, Refused, TINY_BYTES};

/// Enough to recognise a format and the memory that it needs.
const HEAD_BYTES: usize = 18;

/// Largest window of zstd and brotli, which is what a decoder must keep. SDKs use 2 MiB
/// (Rust), 4 MiB (brotli) and 8 MiB (Go). Only zstd's levels above 19 use more.
const MAX_WINDOW: u64 = 8 * 1024 * 1024;

/// Time for reading the rest of a body that was refused. Without that, the client
/// often gets a connection reset instead of the answer.
const DRAIN: Duration = Duration::from_secs(5);

/// How long a body that is still arriving keeps its [`Place`]. A slow client then
/// goes on without one: it must not keep others out by what it only announced.
const PLACE_TIME: Duration = Duration::from_secs(2);

/// How much larger a body gets if it does not tell.
const USUAL_FACTOR: usize = 10;
/// Deflate cannot do better.
const MAX_FACTOR: usize = 1032;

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
    /// What it will hold in the end, if that is known.
    announced: Option<usize>,
    /// A decoder's copy of the last output, which has up to this size.
    window: usize,
    refused: Option<BodyError>,
}

impl Buffer {
    pub fn new(hold: Hold, limit: usize) -> Self {
        Self {
            data: Vec::new(),
            hold,
            limit,
            announced: None,
            window: 0,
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
            let more = if capacity < 1024 * 1024 {
                capacity
            } else {
                capacity / 4
            };
            let limit = self.announced.unwrap_or(self.limit).min(self.limit);
            let wanted = (capacity + more).max(4096).min(limit).max(needed);
            let window = wanted.min(self.window) - capacity.min(self.window);
            self.hold.grow(wanted - capacity + window)?;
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

    /// Frees the bytes, but keeps their share of the budget for something else.
    pub fn into_hold(self) -> Hold {
        self.hold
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
                output.hold.grow(96 * 1024)?;
                output.window = 1 << brotli_window_log(head);
                let writer = brotli::DecompressorWriter::new(output, 32 * 1024);
                Self::Brotli(Box::new(writer))
            }
            Encoding::Zstd => {
                let window = zstd_window(head).ok_or(BodyError::Corrupt)?;
                if window > MAX_WINDOW {
                    return Err(BodyError::Corrupt);
                }
                let log = window.next_power_of_two().ilog2().max(10);
                output.hold.grow(96 * 1024)?;
                // And a block of input.
                output.window = (1 << log) + 128 * 1024;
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
        output.window = 0;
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

/// Size of the window, which the decoder needs (RFC 8878, 3.1.1.1).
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
    zstd_content(head)
}

/// Size of the content, if the frame tells it (3.1.1.1.4).
fn zstd_content(head: &[u8]) -> Option<u64> {
    let (&descriptor, rest) = head.get(4..)?.split_first()?;
    let has_window = descriptor & 0x20 == 0;
    let size = match descriptor >> 6 {
        0 if has_window => return None,
        n => 1_usize << n,
    };
    let start = usize::from(has_window) + [0, 1, 2, 4][usize::from(descriptor & 3)];
    let mut number = [0; 8];
    number[..size].copy_from_slice(rest.get(start..start + size)?);
    let offset = if size == 2 { 256 } else { 0 };
    Some(u64::from_le_bytes(number).saturating_add(offset))
}

/// How large the body gets, as far as it tells.
fn unpacked_size(encoding: Encoding, body: &[u8]) -> Option<usize> {
    let size = match encoding {
        Encoding::Identity => return Some(body.len()),
        // The last field of the format (RFC 1952, 2.3.1).
        Encoding::Gzip => u64::from(u32::from_le_bytes(*body.last_chunk::<4>()?)),
        Encoding::Zstd => zstd_content(body)?,
        Encoding::Deflate | Encoding::Brotli => return None,
    };
    let size = usize::try_from(size).ok()?;
    let is_possible = encoding != Encoding::Gzip || size <= body.len() * MAX_FACTOR;
    is_possible.then_some(size)
}

pub fn decompress(encoding: Encoding, body: &Buffer, limit: usize) -> Result<Buffer, BodyError> {
    let bytes = body.as_slice();
    let head = &bytes[..bytes.len().min(HEAD_BYTES)];
    let mut decoder = Decoder::new(encoding, head, body.another(limit))?;
    decoder.push(bytes)?;
    decoder.finish()
}

pub enum Unpacked {
    /// It was so small that this was done at once.
    Now(Buffer),
    /// Still compressed. `size` is what it will probably have.
    Later { body: Buffer, size: usize },
}

/// Decompresses a small body.
pub fn unpack(encoding: Encoding, body: Buffer) -> Result<Unpacked, BodyError> {
    let sent = body.as_slice().len();
    let size = unpacked_size(encoding, body.as_slice()).unwrap_or(sent * USUAL_FACTOR);
    if sent > INLINE_BYTES || size > INLINE_BYTES {
        return Ok(Unpacked::Later { body, size });
    }
    if encoding == Encoding::Identity {
        return Ok(Unpacked::Now(body));
    }
    match decompress(encoding, &body, INLINE_BYTES) {
        Ok(text) => Ok(Unpacked::Now(text)),
        // It told a wrong size, or none.
        Err(BodyError::TooLarge(_)) => {
            let size = INLINE_BYTES * 4;
            Ok(Unpacked::Later { body, size })
        }
        Err(error) => Err(error),
    }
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
    /// Only for large bodies that arrived fast. Keep it until the request is done.
    pub place: Option<Place>,
}

/// Reads the whole body, of at most `limit` bytes.
pub async fn receive(intake: &Intake, body: Body, limit: usize) -> Result<Received, BodyError> {
    let size = body.size_hint();
    let mut stream = body.into_data_stream();
    let result = if size.lower() > limit as u64 {
        Err(BodyError::TooLarge(limit))
    } else {
        // The kernel keeps what comes meanwhile, so large ones do not wait.
        let announced = usize::try_from(size.lower()).unwrap_or(usize::MAX);
        match wait(announced, || intake.admit().map_err(BodyError::from)).await {
            Ok(hold) => {
                let mut buffer = Buffer::new(hold, limit);
                buffer.announced = size.exact().and_then(|size| usize::try_from(size).ok());
                read(intake, buffer, &mut stream).await
            }
            Err(refused) => Err(refused),
        }
    };
    if let Err(BodyError::TooLarge(_) | BodyError::Busy) = result {
        drain(&mut stream, limit).await;
    }
    result
}

/// Reads the body of a request that is refused for another reason, for the same
/// purpose as [`DRAIN`].
pub async fn discard(body: Body, limit: usize) {
    drain(&mut body.into_data_stream(), limit).await;
}

/// Tries it again for a while if it is about a request of `size` that is small.
async fn wait<T>(
    size: usize,
    mut attempt: impl FnMut() -> Result<T, BodyError>,
) -> Result<T, BodyError> {
    let end = Instant::now() + TINY_TIME;
    loop {
        match attempt() {
            Err(BodyError::Busy) if size <= TINY_BYTES / 2 && Instant::now() < end => {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            result => return result,
        }
    }
}

async fn read(
    intake: &Intake,
    mut buffer: Buffer,
    stream: &mut BodyDataStream,
) -> Result<Received, BodyError> {
    let started = Instant::now();
    let deadline = started + intake.settings.body_timeout;
    let mut pace = Pace::new(started, buffer.announced);
    let mut place = None;
    loop {
        let idle = pace.last() + intake.settings.idle_timeout;
        let mut until = deadline.min(idle).min(Instant::now() + LOOK);
        if place.is_some() {
            until = until.min(started + PLACE_TIME);
        }
        let next = timeout_at(until, stream.next()).await;
        let now = Instant::now();
        let before = buffer.data.len();
        match next {
            Ok(Some(chunk)) => {
                let chunk = chunk.map_err(|error| match Busy::is_in(&error) {
                    true => BodyError::Busy,
                    false => BodyError::Closed,
                })?;
                let total = before + chunk.len();
                let is_large = before <= INLINE_BYTES && total > INLINE_BYTES;
                if is_large && now < started + PLACE_TIME {
                    let size = buffer.announced.unwrap_or(total).max(total);
                    place = Some(intake.budget.place(size)?);
                }
                wait(total, || buffer.push(&chunk)).await?;
                let after = Instant::now();
                pace.skip(after - now);
                pace.add(chunk.len(), after);
            }
            Ok(None) => return Ok(Received { buffer, place }),
            Err(_) if now >= deadline || now >= idle => return Err(BodyError::Stalled(before)),
            Err(_) => {}
        }
        if now >= started + PLACE_TIME {
            place = None;
        }
        if pace.is_too_slow(&intake.budget, Instant::now()) {
            return Err(BodyError::Stalled(buffer.data.len()));
        }
    }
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
        let decode = |encoding, data: &[u8]| decode(encoding, data, 6, 99);
        // Frame headers that ask for windows of 8, 9 and 128 MiB, and nothing else.
        let start = |window| [0x28, 0xb5, 0x2f, 0xfd, 0x00, window];
        let mut frame = start(13 << 3).to_vec();
        // The last block, with one byte.
        frame.extend_from_slice(&[0x09, 0x00, 0x00, b'1']);
        assert_eq!(decode(Encoding::Zstd, &frame).unwrap(), b"1");
        for window in [13 << 3 | 1, 17 << 3, 0xff] {
            frame[5] = window;
            let result = decode(Encoding::Zstd, &frame);
            assert_eq!(result, Err(BodyError::Corrupt), "{window}");
        }
    }

    #[test]
    fn windows_are_counted_as_they_fill() {
        let budget = Arc::new(Budget::new(64 << 20));
        let mut output = Buffer::new(budget.hold(0).unwrap(), 32 << 20);
        output.window = 8 << 20;
        output.reserve(100_000).unwrap();
        assert_eq!(budget.used(), 200_000);
        output.reserve(20 << 20).unwrap();
        assert_eq!(budget.used(), 28 << 20);
    }

    #[test]
    fn sizes_are_known_from_the_format() {
        for size in [0, 255, 256, 300, 70_000] {
            let data = vec![b'a'; size];
            let zstd = zstd::bulk::compress(&data, 3).unwrap();
            assert_eq!(unpacked_size(Encoding::Zstd, &zstd), Some(size));
            let gzip = encode(Encoding::Gzip, &data);
            assert_eq!(unpacked_size(Encoding::Gzip, &gzip), Some(size));
        }
        let streamed = encode(Encoding::Zstd, &[b'a'; 300_000]);
        assert_eq!(unpacked_size(Encoding::Zstd, &streamed), None);
        assert_eq!(unpacked_size(Encoding::Gzip, &[0xff; 20]), None);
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
