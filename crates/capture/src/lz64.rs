//! Decompression of lz-string's `compressToBase64`, which old SDKs use. No crate for
//! it can limit the output, and a few kilobytes can expand to gigabytes.

use crate::body::{BodyError, Buffer};
use crate::intake::{Hold, Refused};

/// Reads numbers from base64 characters of 6 bits, lowest bit of a number first.
/// Other characters are skipped, as in lz-string.
struct Bits<'a> {
    input: std::slice::Iter<'a, u8>,
    value: u32,
    left: u32,
}

impl Bits<'_> {
    fn take(&mut self, count: u32) -> Option<u32> {
        let mut number = 0;
        for position in 0..count {
            if self.left == 0 {
                let value = self.input.find_map(|&c| match c {
                    b'A'..=b'Z' => Some(c - b'A'),
                    b'a'..=b'z' => Some(c - b'a' + 26),
                    b'0'..=b'9' => Some(c - b'0' + 52),
                    b'+' => Some(62),
                    b'/' => Some(63),
                    // Its number is 64, of which only the lower 6 bits count.
                    b'=' => Some(0),
                    _ => None,
                })?;
                self.value = u32::from(value);
                self.left = 6;
            }
            self.left -= 1;
            number |= (self.value >> self.left & 1) << position;
        }
        Some(number)
    }
}

impl<'a> Bits<'a> {
    fn new(input: &'a [u8]) -> Self {
        Self {
            input: input.iter(),
            value: 0,
            left: 0,
        }
    }
}

/// A vector that is counted against the budget.
struct Held<T> {
    items: Vec<T>,
    hold: Hold,
}

impl<T> Held<T> {
    fn reserve(&mut self, more: usize) -> Result<(), Refused> {
        let (len, capacity) = (self.items.len(), self.items.capacity());
        if len + more > capacity {
            let wanted = (capacity * 2).max(len + more).max(1024);
            self.hold.grow((wanted - capacity) * size_of::<T>())?;
            self.items.reserve_exact(wanted - len);
        }
        Ok(())
    }

    fn push(&mut self, item: T) -> Result<(), Refused> {
        self.reserve(1)?;
        self.items.push(item);
        Ok(())
    }
}

/// Text that was already sent, as start and length.
type Range = (u32, u32);

struct Output {
    units: Held<u16>,
    utf8: usize,
    limit: usize,
}

impl Output {
    fn count(&mut self, unit: u16) -> Result<(), BodyError> {
        self.utf8 += match unit {
            0..=0x7f => 1,
            0x80..=0x7ff | 0xd800..=0xdfff => 2,
            _ => 3,
        };
        if self.utf8 > self.limit {
            return Err(BodyError::TooLarge(self.limit));
        }
        Ok(())
    }

    fn push(&mut self, unit: u16) -> Result<Range, BodyError> {
        self.count(unit)?;
        // The limit is far below u32::MAX.
        let start = self.units.items.len() as u32;
        self.units.push(unit)?;
        Ok((start, 1))
    }

    fn copy(&mut self, (start, len): Range) -> Result<Range, BodyError> {
        let (from, count) = (start as usize, len as usize);
        for index in from..from + count {
            self.count(self.units.items[index])?;
        }
        let new = self.units.items.len() as u32;
        self.units.reserve(count)?;
        self.units.items.extend_from_within(from..from + count);
        Ok((new, len))
    }
}

/// Decompresses to UTF-8. `output` gives the limit and the budget.
pub fn decompress(input: &[u8], output: Buffer, limit: usize) -> Result<Buffer, BodyError> {
    let mut text = Output {
        units: Held {
            items: Vec::new(),
            hold: output.hold().another(),
        },
        utf8: 0,
        limit,
    };
    expand(&mut Bits::new(input), &mut text)?;

    let mut output = output;
    output.reserve(text.utf8)?;
    for char in char::decode_utf16(text.units.items.iter().copied()) {
        let char = char.map_err(|_| BodyError::Corrupt)?;
        output.push(char.encode_utf8(&mut [0; 4]).as_bytes())?;
    }
    Ok(output)
}

fn expand(bits: &mut Bits<'_>, text: &mut Output) -> Result<(), BodyError> {
    const CORRUPT: BodyError = BodyError::Corrupt;
    let mut last = match bits.take(2) {
        // Nothing at all is an empty text.
        None | Some(2) => return Ok(()),
        Some(0) => text.push(bits.take(8).ok_or(CORRUPT)? as u16)?,
        Some(1) => text.push(bits.take(16).ok_or(CORRUPT)? as u16)?,
        Some(_) => return Err(CORRUPT),
    };
    // Entries 0 to 2 are codes, not text.
    let mut entries = Held {
        items: Vec::new(),
        hold: text.units.hold.another(),
    };
    for entry in [(0, 0), (0, 0), (0, 0), last] {
        entries.push(entry)?;
    }
    let mut width = 3;
    let mut left = 4_u64;
    let added = |left: &mut u64, width: &mut u32| {
        *left -= 1;
        if *left == 0 {
            *left = 1 << *width;
            *width += 1;
        }
    };
    loop {
        if width > 31 {
            return Err(CORRUPT);
        }
        let new = match bits.take(width).ok_or(CORRUPT)? {
            code @ (0 | 1) => {
                let unit = bits.take(8 << code).ok_or(CORRUPT)?;
                let range = text.push(unit as u16)?;
                entries.push(range)?;
                added(&mut left, &mut width);
                range
            }
            2 => return Ok(()),
            code => match entries.items.get(code as usize) {
                Some(&range) => text.copy(range)?,
                // The entry that is about to be made: the last text and its first unit.
                None if code as usize == entries.items.len() => {
                    let (start, len) = text.copy(last)?;
                    text.push(text.units.items[last.0 as usize])?;
                    (start, len + 1)
                }
                None => return Err(CORRUPT),
            },
        };
        // `new` directly follows `last`, so this is `last` and the first unit of `new`.
        entries.push((last.0, last.1 + 1))?;
        added(&mut left, &mut width);
        last = new;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::intake::Budget;
    use std::sync::Arc;

    fn run(input: &str, limit: usize) -> Result<String, BodyError> {
        let budget = Arc::new(Budget::new(1 << 30));
        let output = Buffer::new(budget.hold(0).unwrap(), limit);
        let output = decompress(input.as_bytes(), output, limit)?;
        Ok(String::from_utf8(output.as_slice().to_vec()).unwrap())
    }

    #[test]
    fn agrees_with_another_implementation() {
        let mut texts = vec![String::new(), "a".into(), "🦔 ü ✓ \u{ffff}\0".repeat(50)];
        texts.push((0..3000).map(|n| format!("{{\"n\":{n}}}")).collect());
        for text in texts {
            let units: Vec<u16> = text.encode_utf16().collect();
            let compressed = lz_str::compress_to_base64(&units);
            assert_eq!(run(&compressed, 1 << 20).unwrap(), text);
            if !text.is_empty() {
                let error = run(&compressed, text.len() - 1);
                assert_eq!(error, Err(BodyError::TooLarge(text.len() - 1)));
            }
        }
    }

    #[test]
    fn a_bomb_is_refused() {
        // An `a`, then 10,000 times the entry that is about to be made, which is one
        // unit longer each time: 50 million units.
        let mut bits = vec![false; 2];
        let mut write = |number: u32, width: u32| {
            bits.extend((0..width).map(|position| number >> position & 1 == 1));
        };
        write(u32::from(b'a'), 8);
        for code in 4..10_004_u32 {
            // The reader's dictionary has `code` entries.
            write(code, code.ilog2() + 1);
        }
        let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let letter = |bits: &[bool]| {
            let index = (0..6).fold(0, |sum, n| {
                sum * 2 + usize::from(bits.get(n) == Some(&true))
            });
            char::from(alphabet[index])
        };
        let bomb: String = bits.chunks(6).map(letter).collect();
        assert!(bomb.len() < 50_000);
        assert_eq!(
            run(&bomb, 100 << 20),
            Err(BodyError::Corrupt),
            "no end mark"
        );

        // What it needs before there is any output is counted too.
        let budget = Arc::new(Budget::new(16 << 20));
        let output = Buffer::new(budget.hold(0).unwrap(), 100 << 20);
        let result = decompress(bomb.as_bytes(), output, 100 << 20);
        assert_eq!(result.err(), Some(BodyError::TooLarge(12 << 20)));
        assert_eq!(budget.used(), 0);
        assert_eq!(run(&bomb, 1 << 20), Err(BodyError::TooLarge(1 << 20)));
    }
}
