//! What an APK says about itself: a zip file with a manifest and a table of texts, both in
//! Android's binary form. The file can come from anywhere, so nothing in it is trusted:
//! whatever does not fit ends in `None`. So does what could show us one id and Android another.

use std::io::{Read, Seek, SeekFrom};

use agent_mobile_core::flate2::read::DeflateDecoder;

use crate::apps::Package;

const LARGEST_PART: u64 = 128 * 1024 * 1024;

const STRINGS: u16 = 0x0001;
const TABLE: u16 = 0x0002;
const XML: u16 = 0x0003;
const START_ELEMENT: u16 = 0x0102;
const RESOURCE_IDS: u16 = 0x0180;
const TABLE_PACKAGE: u16 = 0x0200;
const TABLE_TYPE: u16 = 0x0201;

const LABEL: u32 = 0x0101_0001;
const VERSION_NAME: u32 = 0x0101_021C;
const VERSION_CODE: u32 = 0x0101_021B;

pub fn read(mut file: impl Read + Seek) -> Option<Package> {
    let entries = directory(&mut file)?;
    let manifest = part(&mut file, &entries, "AndroidManifest.xml")?;
    let manifest = Manifest::read(&manifest)?;
    let table = part(&mut file, &entries, "resources.arsc");
    let text = |value: Option<Value>| {
        let text = match value? {
            Value::Text(text) => text,
            Value::Reference(id) => lookup(table.as_deref()?, id)?,
            Value::Number(number) => number.to_string(),
        };
        (!text.trim().is_empty()).then_some(text)
    };
    let id = manifest.id;
    Some(Package {
        name: text(manifest.label).unwrap_or_else(|| id.clone()),
        version: text(manifest.version_name).or_else(|| text(manifest.version_code)),
        id,
    })
}

/// Of two, Android could take the other one.
fn only<T>(mut found: impl Iterator<Item = T>) -> Option<T> {
    let one = found.next()?;
    found.next().is_none().then_some(one)
}

// The zip file.

struct Entry {
    name: Vec<u8>,
    method: u16,
    packed: u64,
    size: u64,
    at: u64,
}

/// Its end says where the list of its parts is.
fn directory(file: &mut (impl Read + Seek)) -> Option<Vec<Entry>> {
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

fn part(file: &mut (impl Read + Seek), entries: &[Entry], name: &str) -> Option<Vec<u8>> {
    const STORED: u16 = 0;
    const DEFLATED: u16 = 8;
    let entry = only(entries.iter().filter(|entry| entry.name == name.as_bytes()))?;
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

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    let bytes = data.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes(bytes.try_into().ok()?))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

fn usize_at(data: &[u8], at: usize) -> Option<usize> {
    u32_at(data, at)?.try_into().ok()
}

// Both files are made of chunks: a kind, the length of the head, and the whole length.

struct Chunk<'a> {
    kind: u16,
    head: usize,
    data: &'a [u8],
}

impl<'a> Chunk<'a> {
    fn first(data: &'a [u8]) -> Option<Self> {
        let head = usize::from(u16_at(data, 2)?);
        let length = usize_at(data, 4)?;
        if head < 8 || length < head {
            return None;
        }
        Some(Self {
            kind: u16_at(data, 0)?,
            head,
            data: data.get(..length)?,
        })
    }

    fn body(&self) -> &'a [u8] {
        &self.data[self.head..]
    }

    fn inner(&self) -> impl Iterator<Item = Chunk<'a>> {
        let mut rest = self.body();
        std::iter::from_fn(move || {
            let chunk = Chunk::first(rest)?;
            rest = &rest[chunk.data.len()..];
            Some(chunk)
        })
    }

    /// For a chunk of strings.
    fn string(&self, index: u32) -> Option<String> {
        const UTF8: u32 = 0x100;
        let index: usize = index.try_into().ok()?;
        if index >= usize_at(self.data, 8)? {
            return None;
        }
        let start = usize_at(self.data, 20)?;
        let offset = usize_at(self.data, self.head + index * 4)?;
        let text = self.data.get(start.checked_add(offset)?..)?;
        match u32_at(self.data, 16)? & UTF8 {
            0 => utf16(text),
            _ => utf8(text),
        }
    }
}

const LONGEST_STRING: usize = 0x7FFF;

/// Two lengths, in characters and in bytes. Each has two bytes when the first bit is set.
fn utf8(text: &[u8]) -> Option<String> {
    let mut at = 0;
    let mut length = || {
        let first = usize::from(*text.get(at)?);
        at += 1;
        if first < 0x80 {
            return Some(first);
        }
        let second = usize::from(*text.get(at)?);
        at += 1;
        Some((first & 0x7F) << 8 | second)
    };
    length()?;
    let bytes = length()?;
    Some(String::from_utf8_lossy(text.get(at..at + bytes)?).into_owned())
}

fn utf16(text: &[u8]) -> Option<String> {
    let first = usize::from(u16_at(text, 0)?);
    let (length, at) = match first & 0x8000 {
        0 => (first, 2),
        _ => ((first & 0x7FFF) << 16 | usize::from(u16_at(text, 2)?), 4),
    };
    if length > LONGEST_STRING {
        return None;
    }
    let bytes = text.get(at..at + length * 2)?;
    let units = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]));
    Some(
        char::decode_utf16(units)
            .map(|c| c.unwrap_or('\u{FFFD}'))
            .collect(),
    )
}

enum Value {
    Text(String),
    Reference(u32),
    Number(u32),
}

impl Value {
    /// A length, a kind and four bytes.
    fn read(data: &[u8], strings: &Chunk) -> Option<Self> {
        let value = u32_at(data, 4)?;
        match data.get(3)? {
            0x01 => Some(Self::Reference(value)),
            0x03 => strings.string(value).map(Self::Text),
            0x10 | 0x11 => Some(Self::Number(value)),
            _ => None,
        }
    }
}

// The manifest.

struct Manifest {
    id: String,
    version_name: Option<Value>,
    version_code: Option<Value>,
    label: Option<Value>,
}

impl Manifest {
    fn read(data: &[u8]) -> Option<Self> {
        let xml = Chunk::first(data).filter(|xml| xml.kind == XML)?;
        let strings = only(xml.inner().filter(|chunk| chunk.kind == STRINGS))?;
        let ids = xml.inner().find(|chunk| chunk.kind == RESOURCE_IDS);
        let name = |element: &Chunk| strings.string(u32_at(element.body(), 4)?);
        let mut elements = xml.inner().filter(|chunk| chunk.kind == START_ELEMENT);
        let root = elements.next()?;
        if name(&root)? != "manifest" {
            return None;
        }
        let application = elements.find(|element| name(element).as_deref() == Some("application"));
        // Android goes by the number of these, and tools may leave their names empty.
        let value = |element: &Chunk, id: u32| {
            let ids = ids.as_ref()?;
            let attributes = attributes(element)?;
            let found = attributes.iter().find(|found| found.id(ids) == Some(id))?;
            Value::read(found.value, &strings)
        };
        Some(Self {
            id: package(&attributes(&root)?, &strings)?,
            version_name: value(&root, VERSION_NAME),
            version_code: value(&root, VERSION_CODE),
            label: application.and_then(|application| value(&application, LABEL)),
        })
    }
}

/// The id of the app. Android goes by the name here, wants it without a namespace, and reads
/// the text of the source instead of the value.
fn package(attributes: &[Attribute], strings: &Chunk) -> Option<String> {
    const NONE: u32 = u32::MAX;
    let name = |attribute: &Attribute| strings.string(attribute.name);
    let could_be = |attribute: &&Attribute| name(attribute).is_none_or(|name| name == "package");
    let package = only(attributes.iter().filter(could_be))?;
    match package.namespace {
        NONE => strings.string(package.source),
        _ => None,
    }
}

/// All but the value are numbers of strings.
struct Attribute<'a> {
    namespace: u32,
    name: u32,
    source: u32,
    value: &'a [u8],
}

impl Attribute<'_> {
    fn id(&self, ids: &Chunk) -> Option<u32> {
        u32_at(ids.body(), usize::try_from(self.name).ok()?.checked_mul(4)?)
    }
}

fn attributes<'a>(element: &Chunk<'a>) -> Option<Vec<Attribute<'a>>> {
    const SHORTEST: usize = 20;
    let body = element.body();
    let start = usize::from(u16_at(body, 8)?);
    let size = usize::from(u16_at(body, 10)?);
    let count = usize::from(u16_at(body, 12)?);
    if size < SHORTEST {
        return None;
    }
    (0..count)
        .map(|index| {
            let attribute = body.get(start + index * size..)?;
            Some(Attribute {
                namespace: u32_at(attribute, 0)?,
                name: u32_at(attribute, 4)?,
                source: u32_at(attribute, 8)?,
                value: attribute.get(12..20)?,
            })
        })
        .collect()
}

// The table of texts.

fn lookup(table: &[u8], id: u32) -> Option<String> {
    const LONGEST_CHAIN: usize = 8;
    let mut id = id;
    for _ in 0..LONGEST_CHAIN {
        match value_of(table, id)? {
            Value::Text(text) => return Some(text),
            Value::Reference(next) => id = next,
            Value::Number(_) => return None,
        }
    }
    None
}

/// The one that is used when no language fits, or any other.
fn value_of(table: &[u8], id: u32) -> Option<Value> {
    let table = Chunk::first(table).filter(|table| table.kind == TABLE)?;
    let strings = table.inner().find(|chunk| chunk.kind == STRINGS)?;
    let package = table
        .inner()
        .find(|chunk| chunk.kind == TABLE_PACKAGE && u32_at(chunk.data, 8) == Some(id >> 24))?;
    let kind = (id >> 16) as u8;
    let mut any = None;
    let texts = package.inner().filter(|chunk| chunk.kind == TABLE_TYPE);
    for texts in texts.filter(|texts| texts.data.get(8) == Some(&kind)) {
        let value = entry(&texts, id & 0xFFFF).and_then(|value| Value::read(value, &strings));
        if value.is_some() && is_default(&texts) {
            return value;
        }
        any = any.or(value);
    }
    any
}

/// The settings of the phone for which these texts are meant, after their length.
fn is_default(texts: &Chunk) -> bool {
    let settings = || {
        let length = usize_at(texts.data, 20)?;
        texts.data.get(24..20usize.checked_add(length)?)
    };
    settings().is_some_and(|settings| settings.iter().all(|byte| *byte == 0))
}

/// Newer tools write shorter tables, so there are three ways to list the entries and two to
/// write one.
fn entry<'a>(texts: &Chunk<'a>, index: u32) -> Option<&'a [u8]> {
    const SPARSE: u8 = 1;
    const SHORT_OFFSETS: u8 = 2;
    const COMPLEX: u16 = 1;
    const COMPACT: u16 = 8;
    let flags = *texts.data.get(9)?;
    let count = u32_at(texts.data, 12)?;
    let list = texts.body();
    let offset = if flags & SPARSE != 0 {
        let pairs = list.chunks_exact(4).take(count as usize);
        let pair = { pairs }.find(|pair| u16_at(pair, 0).map(u32::from) == Some(index))?;
        usize::from(u16_at(pair, 2)?) * 4
    } else if index >= count {
        return None;
    } else if flags & SHORT_OFFSETS != 0 {
        let offset = u16_at(list, index as usize * 2)?;
        (offset != u16::MAX).then_some(usize::from(offset) * 4)?
    } else {
        let offset = u32_at(list, index as usize * 4)?;
        (offset != u32::MAX).then_some(offset as usize)?
    };
    let start = usize_at(texts.data, 16)?.checked_add(offset)?;
    let entry = texts.data.get(start..)?;
    let flags = u16_at(entry, 2)?;
    if flags & COMPACT != 0 {
        // The kind and the value are at the same places as in a value of the long form.
        return entry.get(..8);
    }
    if flags & COMPLEX != 0 {
        return None;
    }
    entry.get(usize::from(u16_at(entry, 0)?)..)
}

#[cfg(test)]
#[path = "apk_tests.rs"]
mod tests;
