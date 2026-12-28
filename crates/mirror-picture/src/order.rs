//! Says in the stream that its pictures come in the order in which they are shown.
//!
//! Phones send them so, but leave that unsaid, and then a decoder keeps back as many pictures as could
//! still change places. The word for it is `bitstream_restriction`, at the end of the sequence
//! parameter set (ITU-T H.264, 7.3.2.1.1 and E.1.1).

const START: [u8; 3] = [0, 0, 1];
const SPS: u8 = 7;

/// The picture with that said in all of its parameter sets. What cannot be read stays as it is.
pub(crate) fn say_in_order(picture: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(picture.len() + 16);
    let mut rest = picture;
    while let Some(start) = find(rest) {
        let (before, unit) = rest.split_at(start + START.len());
        out.extend_from_slice(before);
        let end = find(unit).unwrap_or(unit.len());
        // Zeros in front of the next start code belong to that one.
        let end = end
            - unit[..end]
                .iter()
                .rev()
                .take_while(|&&byte| byte == 0)
                .count();
        let (unit, after) = unit.split_at(end);
        match unit {
            [first, body @ ..] if first & 0x1f == SPS => {
                out.push(*first);
                let said = rewrite(&unescape(body)).map(|sps| escape(&sps));
                out.extend(said.as_deref().unwrap_or(body));
            }
            _ => out.extend_from_slice(unit),
        }
        rest = after;
    }
    out.extend_from_slice(rest);
    out
}

fn find(bytes: &[u8]) -> Option<usize> {
    bytes.windows(START.len()).position(|bytes| bytes == START)
}

/// `None` if it is said already, or if this is no parameter set.
fn rewrite(sps: &[u8]) -> Option<Vec<u8>> {
    let mut bits = Bits { bytes: sps, at: 0 };
    let references = skip_to_vui(&mut bits)?;
    let mut out;
    if bits.flag()? {
        skip_vui(&mut bits)?;
        let end = bits.at;
        if bits.flag()? {
            return None;
        }
        out = Out::copy(sps, end);
    } else {
        out = Out::copy(sps, bits.at - 1);
        out.flag(true);
        // Nothing about the shape, the colours, the time and so on.
        out.flags(&[false; 8]);
    }
    out.flag(true);
    // The first five say what holds anyway when nothing is said. Then no picture is shown later than
    // one that comes after it, and none is kept that is not needed for others.
    out.flag(true);
    out.numbers(&[2, 1, 16, 16, 0, references.max(1)]);
    out.flag(true);
    Some(out.bytes)
}

/// Up to the flag that says whether a VUI follows. Returns the number of reference frames.
fn skip_to_vui(bits: &mut Bits) -> Option<u32> {
    const WITH_CHROMA: [u32; 13] = [100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135];
    let profile = bits.take(8)?;
    bits.take(16)?;
    bits.number()?;
    if WITH_CHROMA.contains(&profile) {
        let chroma = bits.number()?;
        if chroma == 3 {
            bits.flag()?;
        }
        bits.numbers(2)?;
        bits.flag()?;
        if bits.flag()? {
            skip_scaling(bits, if chroma == 3 { 12 } else { 8 })?;
        }
    }
    bits.number()?;
    match bits.number()? {
        0 => bits.numbers(1)?,
        1 => {
            bits.flag()?;
            bits.numbers(2)?;
            let count = bits.number()?;
            bits.numbers(count)?;
        }
        _ => {}
    }
    let references = bits.number()?;
    bits.flag()?;
    bits.numbers(2)?;
    if !bits.flag()? {
        bits.flag()?;
    }
    bits.flag()?;
    if bits.flag()? {
        bits.numbers(4)?;
    }
    Some(references)
}

fn skip_scaling(bits: &mut Bits, lists: usize) -> Option<()> {
    for list in 0..lists {
        if !bits.flag()? {
            continue;
        }
        let mut next = 8;
        for _ in 0..if list < 6 { 16 } else { 64 } {
            // A signed number: 1, -1, 2, -2 and so on.
            let code = i64::from(bits.number()?);
            let change = if code % 2 == 1 {
                (code + 1) / 2
            } else {
                -code / 2
            };
            next = (next + change).rem_euclid(256);
            if next == 0 {
                break;
            }
        }
    }
    Some(())
}

/// Up to the flag that says whether a restriction follows.
fn skip_vui(bits: &mut Bits) -> Option<()> {
    const OTHER_SHAPE: u32 = 255;
    if bits.flag()? && bits.take(8)? == OTHER_SHAPE {
        bits.take(32)?;
    }
    if bits.flag()? {
        bits.flag()?;
    }
    if bits.flag()? {
        bits.take(4)?;
        if bits.flag()? {
            bits.take(24)?;
        }
    }
    if bits.flag()? {
        bits.numbers(2)?;
    }
    if bits.flag()? {
        bits.take(32)?;
        bits.take(32)?;
        bits.flag()?;
    }
    let mut buffered = false;
    for _ in 0..2 {
        if bits.flag()? {
            buffered = true;
            skip_buffer(bits)?;
        }
    }
    if buffered {
        bits.flag()?;
    }
    bits.flag()?;
    Some(())
}

fn skip_buffer(bits: &mut Bits) -> Option<()> {
    let count = bits.number()?.checked_add(1)?;
    bits.take(8)?;
    for _ in 0..count {
        bits.numbers(2)?;
        bits.flag()?;
    }
    bits.take(20)?;
    Some(())
}

struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn flag(&mut self) -> Option<bool> {
        let byte = self.bytes.get(self.at / 8)?;
        let bit = byte >> (7 - self.at % 8) & 1;
        self.at += 1;
        Some(bit == 1)
    }

    fn take(&mut self, count: u32) -> Option<u32> {
        (0..count).try_fold(0, |value, _| Some(value << 1 | u32::from(self.flag()?)))
    }

    /// As many zeros as digits follow the first one.
    fn number(&mut self) -> Option<u32> {
        let mut digits = 0;
        while !self.flag()? {
            digits += 1;
        }
        if digits > 31 {
            return None;
        }
        Some((1 << digits) - 1 + self.take(digits)?)
    }

    fn numbers(&mut self, count: u32) -> Option<()> {
        (0..count).try_for_each(|_| self.number().map(drop))
    }
}

struct Out {
    bytes: Vec<u8>,
    /// Bits in the last byte, 0 if it is full.
    used: usize,
}

impl Out {
    fn copy(bytes: &[u8], bits: usize) -> Self {
        let mut bytes = bytes[..bits.div_ceil(8)].to_vec();
        let used = bits % 8;
        if let Some(last) = bytes.last_mut().filter(|_| used > 0) {
            *last &= 0xff << (8 - used);
        }
        Self { bytes, used }
    }

    fn flag(&mut self, on: bool) {
        if self.used == 0 {
            self.bytes.push(0);
        }
        if let Some(last) = self.bytes.last_mut() {
            *last |= u8::from(on) << (7 - self.used);
        }
        self.used = (self.used + 1) % 8;
    }

    fn flags(&mut self, on: &[bool]) {
        on.iter().for_each(|&on| self.flag(on));
    }

    fn numbers(&mut self, values: &[u32]) {
        values.iter().for_each(|&value| self.number(value));
    }

    fn number(&mut self, value: u32) {
        let code = u64::from(value) + 1;
        let digits = code.ilog2();
        (0..digits).for_each(|_| self.flag(false));
        (0..=digits)
            .rev()
            .for_each(|digit| self.flag(code >> digit & 1 == 1));
    }
}

/// Two zeros are followed by a 3 wherever a start code could be seen.
fn unescape(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut zeros = 0;
    for &byte in bytes {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        out.push(byte);
    }
    out
}

fn escape(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 4);
    let mut zeros = 0;
    for &byte in bytes {
        if zeros >= 2 && byte <= 3 {
            out.push(3);
            zeros = 0;
        }
        zeros = if byte == 0 { zeros + 1 } else { 0 };
        out.push(byte);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLIP: &[u8] = include_bytes!("../clips/long.h264");

    /// Of a parameter set with a VUI that says something of everything, and nothing about the order.
    fn full(restricted: bool) -> Vec<u8> {
        let mut out = Out {
            bytes: vec![100, 0, 51],
            used: 0,
        };
        // Id, chroma, two depths, then a scaling matrix with one short list and one that ends early.
        out.numbers(&[0, 1, 0, 0]);
        out.flags(&[false, true, true]);
        out.numbers(&[0; 16]);
        out.flag(true);
        // Minus 8, which ends the list.
        out.number(16);
        out.flags(&[false; 6]);
        // Frame number, order of type 1 with two offsets, then 4 references.
        out.numbers(&[0, 1]);
        out.flag(false);
        out.numbers(&[3, 4, 2, 5, 6, 4]);
        out.flag(false);
        out.numbers(&[80, 175]);
        // Fields, then the crop.
        out.flags(&[false, true, true, true]);
        out.numbers(&[0, 6, 0, 19]);
        // The VUI: a shape of its own, overscan, colours, place of the chroma, time.
        out.flags(&[true, true]);
        out.flags(&[true; 8]);
        out.flags(&[false; 32]);
        out.flags(&[true, false, true]);
        out.flags(&[true; 4]);
        out.flag(true);
        out.flags(&[false; 24]);
        out.flag(true);
        out.numbers(&[1, 1]);
        out.flag(true);
        out.flags(&[true; 65]);
        // Two buffers, the second with two parts.
        for parts in 1..3 {
            out.flag(true);
            out.number(parts - 1);
            out.flags(&[false; 8]);
            for _ in 0..parts {
                out.numbers(&[7, 8]);
                out.flag(true);
            }
            out.flags(&[false; 20]);
        }
        out.flags(&[true, true]);
        out.flag(restricted);
        if restricted {
            out.flag(true);
            out.numbers(&[2, 1, 16, 16, 0, 4]);
        }
        out.flag(true);
        out.bytes
    }

    #[test]
    fn it_is_said_at_the_end_of_the_vui_and_only_once() {
        assert_eq!(rewrite(&full(false)), Some(full(true)));
        assert_eq!(rewrite(&full(true)), None);
    }

    #[test]
    fn a_stream_without_a_vui_gets_one() {
        let said = say_in_order(CLIP);
        assert!(said.len() > CLIP.len());
        // Only the parameter set at the start is another.
        let after = CLIP
            .windows(5)
            .position(|unit| unit == [0, 0, 0, 1, 0x28])
            .unwrap();
        assert!(said.ends_with(&CLIP[after..]));
        assert_eq!(say_in_order(&said), said);

        let sps = &said[5..said.len() - (CLIP.len() - after)];
        let sps = unescape(sps);
        let mut bits = Bits { bytes: &sps, at: 0 };
        assert_eq!(skip_to_vui(&mut bits), Some(4));
        assert_eq!(bits.flag(), Some(true));
        skip_vui(&mut bits).unwrap();
        assert_eq!(bits.take(2), Some(0b11));
        let numbers: Vec<_> = (0..6).map(|_| bits.number().unwrap()).collect();
        assert_eq!(numbers, [2, 1, 16, 16, 0, 4]);
        assert_eq!(bits.flag(), Some(true));
        assert!(sps.len() * 8 - bits.at < 8);
    }

    #[test]
    fn what_cannot_be_read_stays() {
        let whole = full(false);
        // The last byte holds only the end mark and part of the flags before it.
        for length in 0..whole.len() - 1 {
            assert_eq!(rewrite(&whole[..length]), None, "{length} bytes");
        }
        let odd: [&[u8]; 7] = [
            &[],
            &[0, 0, 1],
            &[0, 0, 0, 1, 0x67],
            &[0, 0, 1, 0x67, 100],
            &[0, 0, 1, 0x41, 1, 2, 0, 0, 0, 1, 0x41, 3],
            &[7; 9],
            &[0; 9],
        ];
        for bytes in odd {
            assert_eq!(say_in_order(bytes), bytes);
        }
    }

    #[test]
    fn start_codes_cannot_appear_inside() {
        let plain = [0, 0, 1, 0, 0, 0, 0, 3, 9, 0, 0, 4];
        let safe = [0, 0, 3, 1, 0, 0, 3, 0, 0, 3, 3, 9, 0, 0, 4];
        assert_eq!(escape(&plain), safe);
        assert_eq!(unescape(&safe), plain);
    }

    #[test]
    fn numbers_survive_a_round_trip() {
        for value in [0, 1, 2, 7, 8, 255, 65_535, u32::MAX - 1] {
            let mut out = Out {
                bytes: Vec::new(),
                used: 0,
            };
            out.flag(true);
            out.number(value);
            let mut bits = Bits {
                bytes: &out.bytes,
                at: 1,
            };
            assert_eq!(bits.number(), Some(value));
        }
    }
}
