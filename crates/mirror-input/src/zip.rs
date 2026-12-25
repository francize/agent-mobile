//! Reads zip files, which is what the packages of both kinds of phones are. They can come from
//! anywhere, so whatever does not fit ends in `None`.

use std::io::{Read, Seek, SeekFrom};

use agent_mobile_core::flate2::read::DeflateDecoder;

const LARGEST_PART: u64 = 128 * 1024 * 1024;

pub struct Entry {
    pub name: Vec<u8>,
    method: u16,
    packed: u64,
    size: u64,
    at: u64,
}

/// Its end says where the list of its parts is.
pub fn directory(file: &mut (impl Read + Seek)) -> Option<Vec<Entry>> {
    const END: usize = 22;
    let length = file.seek(SeekFrom::End(0)).ok()?;
    let tail = length.min(END as u64 + 0xFFFF);
    let tail = slice_of(file, length - tail, tail)?;
    let end = (0..=tail.len().checked_sub(END)?)
        .rev()
        .find(|&at| tail[at..].starts_with(b"PK\x05\x06"))?;
    let size = u32_at(&tail, end + 12)?;
    let start = u32_at(&tail, end + 16)?;
    if u64::from(size) > length {
        return None;
    }
    let list = slice_of(file, start.into(), size.into())?;
    let mut entries = Vec::new();
    let mut rest = &list[..];
    while rest.starts_with(b"PK\x01\x02") {
        let name = usize::from(u16_at(rest, 28)?);
        let others = usize::from(u16_at(rest, 30)?) + usize::from(u16_at(rest, 32)?);
        entries.push(Entry {
            name: rest.get(46..46 + name)?.into(),
            method: u16_at(rest, 10)?,
            packed: u32_at(rest, 20)?.into(),
            size: u32_at(rest, 24)?.into(),
            at: u32_at(rest, 42)?.into(),
        });
        rest = rest.get(46 + name + others..)?;
    }
    Some(entries)
}

pub fn part(file: &mut (impl Read + Seek), entries: &[Entry], name: &[u8]) -> Option<Vec<u8>> {
    const STORED: u16 = 0;
    const DEFLATED: u16 = 8;
    let entry = only(entries.iter().filter(|entry| entry.name == name))?;
    if entry.size.max(entry.packed) > LARGEST_PART {
        return None;
    }
    let head = slice_of(file, entry.at, 30)?;
    let skip = 30 + u64::from(u16_at(&head, 26)?) + u64::from(u16_at(&head, 28)?);
    let packed = slice_of(file, entry.at + skip, entry.packed)?;
    match entry.method {
        STORED => return Some(packed),
        DEFLATED => {}
        _ => return None,
    }
    let mut data = Vec::new();
    let mut unpacked = DeflateDecoder::new(&packed[..]).take(LARGEST_PART);
    unpacked.read_to_end(&mut data).ok()?;
    Some(data)
}

fn slice_of(file: &mut (impl Read + Seek), at: u64, length: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut data = Vec::new();
    file.take(length).read_to_end(&mut data).ok()?;
    (data.len() as u64 == length).then_some(data)
}

/// Of two, the phone could take the other one.
pub fn only<T>(mut found: impl Iterator<Item = T>) -> Option<T> {
    let one = found.next()?;
    found.next().is_none().then_some(one)
}

pub fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    let bytes = data.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes(bytes.try_into().ok()?))
}

pub fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}
