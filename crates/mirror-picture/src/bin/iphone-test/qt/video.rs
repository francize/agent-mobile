//! QuickTime sample buffers contain length-prefixed AVC. The Windows decoder accepts Annex B.
use super::{Context, Result, ensure, take};

const START: [u8; 4] = [0, 0, 0, 1];

pub(super) struct Avc {
    width: usize,
    sets: Vec<u8>,
}

fn unit<'a>(data: &mut &'a [u8], width: usize) -> Result<&'a [u8]> {
    let (prefix, rest) = data.split_at_checked(width).context("short NAL length")?;
    let n = prefix
        .iter()
        .fold(0usize, |a, b| (a << 8) | usize::from(*b));
    ensure!(n > 0, "empty NAL");
    let (nal, after) = rest.split_at_checked(n).context("truncated NAL")?;
    *data = after;
    Ok(nal)
}

impl Avc {
    fn read(record: &[u8]) -> Result<Self> {
        ensure!(record.len() >= 7 && record[0] == 1, "invalid avcC");
        let width = 1 + (record[4] & 3) as usize;
        let mut sets = Vec::new();
        let mut rest = &record[5..];
        for (mask, kind) in [(31, 7), (255, 8)] {
            let (&count, after) = rest.split_first().context("missing parameter sets")?;
            rest = after;
            ensure!(count & mask > 0, "no H.264 parameter sets");
            for _ in 0..(count & mask) {
                let nal = unit(&mut rest, 2)?;
                ensure!(nal[0] & 31 == kind, "wrong parameter set");
                sets.extend(START);
                sets.extend(nal);
            }
        }
        Ok(Self { width, sets })
    }

    fn picture(&self, mut data: &[u8]) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(data.len());
        let mut key = false;
        while !data.is_empty() {
            let nal = unit(&mut data, self.width)?;
            key |= nal[0] & 31 == 5;
            out.extend(START);
            out.extend(nal);
        }
        if key {
            out.splice(..0, self.sets.iter().copied());
        }
        Ok(out)
    }
}

fn value<'a>(mut dict: &'a [u8], key: &[u8]) -> Result<Option<([u8; 4], &'a [u8])>> {
    while !dict.is_empty() {
        let (kind, mut pair) = take(&mut dict)?;
        if &kind != b"keyv" {
            continue;
        }
        let (_, name) = take(&mut pair)?;
        if name == key || (key.len() == 2 && name.starts_with(key)) {
            return take(&mut pair).map(Some);
        }
    }
    Ok(None)
}

fn description(mut fields: &[u8]) -> Result<Option<Avc>> {
    let mut info = None;
    while !fields.is_empty() {
        let (kind, data) = take(&mut fields)?;
        match &kind {
            b"codc" => ensure!(
                data == b"1cva" || data == b"avc1",
                "QuickTime codec is not H.264 / 不是 H.264，请使用模式 5"
            ),
            b"extn" => {
                if let Some((_, nested)) = value(data, &49u16.to_le_bytes())?
                    && let Some((_, record)) = value(nested, &105u16.to_le_bytes())?
                {
                    info = Some(Avc::read(record)?);
                }
            }
            _ => {}
        }
    }
    Ok(info)
}

pub(super) fn initial(mut data: &[u8]) -> Result<Option<Avc>> {
    if data.is_empty() {
        return Ok(None);
    }
    let (_, dict) = take(&mut data)?;
    match value(dict, b"FormatDescription")? {
        Some((_, fields)) => description(fields),
        None => Ok(None),
    }
}

pub(super) fn sample(mut data: &[u8], format: &mut Option<Avc>) -> Result<Option<Vec<u8>>> {
    let (kind, mut fields) = take(&mut data)?;
    ensure!(&kind == b"sbuf", "missing sample buffer");
    let mut video = None;
    while !fields.is_empty() {
        let (kind, bytes) = take(&mut fields)?;
        match &kind {
            b"fdsc" => {
                if let Some(new) = description(bytes)? {
                    *format = Some(new)
                }
            }
            b"sdat" if !bytes.is_empty() => video = Some(bytes),
            _ => {}
        }
    }
    video
        .map(|bytes| {
            format
                .as_ref()
                .context("missing avcC / 缺少 H.264 参数")?
                .picture(bytes)
        })
        .transpose()
}
