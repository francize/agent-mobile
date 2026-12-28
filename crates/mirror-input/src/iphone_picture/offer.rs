//! What we tell the phone we can show. Given the choice it sends HEVC, which Windows only decodes with
//! an extra download, so the offer names H.264 alone.

use std::io::{Read, Write};

use anyhow::{Context, Result, ensure};
use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use idevice::core_device::{CallInfoBlob, build_screen_video_offer};
use plist::Value;

const MEDIA: &str = "avcMediaStreamNegotiatorMediaBlob";
/// Field numbers of the media blob, see `build_screen_media_blob` in idevice.
const VIDEO: u64 = 5;
const CODEC: u64 = 3;
const CODEC_PAYLOAD_TYPE: u64 = 1;

/// RTP payload types of the two codecs.
pub(super) const H264: u8 = 123;
pub(super) const HEVC: u8 = 100;

pub(super) fn h264_offer(call: &str, caller: &CallInfoBlob, ssrc: u32) -> Result<Vec<u8>> {
    let offer = build_screen_video_offer(call, caller, ssrc)?;
    let mut offer: Value = plist::from_bytes(&offer)?;
    let media = offer
        .as_dictionary_mut()
        .and_then(|offer| offer.get_mut(MEDIA))
        .context("the offer has no media blob")?;
    let both = media.as_data().context("the media blob is no data")?;
    *media = Value::Data(deflate(&without_hevc(&inflate(both)?)?)?);
    let mut bytes = Vec::new();
    plist::to_writer_binary(&mut bytes, &offer)?;
    Ok(bytes)
}

/// Every other byte stays as idevice wrote it.
fn without_hevc(media: &[u8]) -> Result<Vec<u8>> {
    let mut kept = Vec::with_capacity(media.len());
    let mut codecs = Vec::new();
    for field in fields(media)? {
        let Content::Bytes(video) = field.content else {
            kept.extend_from_slice(field.whole);
            continue;
        };
        if field.number != VIDEO {
            kept.extend_from_slice(field.whole);
            continue;
        }
        let mut settings = Vec::with_capacity(video.len());
        for setting in fields(video)? {
            let codec = codec(&setting)?;
            codecs.extend(codec);
            if codec != Some(HEVC.into()) {
                settings.extend_from_slice(setting.whole);
            }
        }
        write_number(&mut kept, VIDEO << 3 | 2);
        write_number(&mut kept, settings.len() as u64);
        kept.extend_from_slice(&settings);
    }
    ensure!(
        codecs == [u64::from(H264), u64::from(HEVC)],
        "idevice offers other codecs than expected: {codecs:?}"
    );
    Ok(kept)
}

/// The payload type, if this setting describes a codec.
fn codec(setting: &Field) -> Result<Option<u64>> {
    let (CODEC, Content::Bytes(codec)) = (setting.number, &setting.content) else {
        return Ok(None);
    };
    let payload_type =
        fields(codec)?
            .into_iter()
            .find_map(|field| match (field.number, field.content) {
                (CODEC_PAYLOAD_TYPE, Content::Number(value)) => Some(value),
                _ => None,
            });
    Ok(payload_type)
}

struct Field<'a> {
    number: u64,
    whole: &'a [u8],
    content: Content<'a>,
}

enum Content<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

/// The fields of a protobuf message. The blob has no fixed-size ones.
fn fields(message: &[u8]) -> Result<Vec<Field<'_>>> {
    let mut fields = Vec::new();
    let mut rest = message;
    while !rest.is_empty() {
        let start = rest;
        let key = read_number(&mut rest)?;
        let content = match key & 7 {
            0 => Content::Number(read_number(&mut rest)?),
            2 => {
                let length = usize::try_from(read_number(&mut rest)?)?;
                let (bytes, after) = rest.split_at_checked(length).context("a cut field")?;
                rest = after;
                Content::Bytes(bytes)
            }
            other => anyhow::bail!("unexpected wire type {other}"),
        };
        fields.push(Field {
            number: key >> 3,
            whole: &start[..start.len() - rest.len()],
            content,
        });
    }
    Ok(fields)
}

fn read_number(rest: &mut &[u8]) -> Result<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (byte, after) = rest.split_first().context("a cut number")?;
        *rest = after;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
    }
    anyhow::bail!("a number of more than 64 bits")
}

fn write_number(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn inflate(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut plain = Vec::new();
    ZlibDecoder::new(bytes).read_to_end(&mut plain)?;
    Ok(plain)
}

fn deflate(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut packed = ZlibEncoder::new(Vec::new(), Compression::default());
    packed.write_all(bytes)?;
    Ok(packed.finish()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SSRC: u32 = 0xDEAD_BEEF;

    fn caller() -> CallInfoBlob {
        CallInfoBlob {
            client_version: 1,
            device_type: "Mac17,7".into(),
            ..Default::default()
        }
    }

    fn open(offer: &[u8]) -> (plist::Dictionary, Vec<u8>) {
        let offer: Value = plist::from_bytes(offer).unwrap();
        let mut offer = offer.into_dictionary().unwrap();
        let media = offer.remove(MEDIA).unwrap().into_data().unwrap();
        (offer, inflate(&media).unwrap())
    }

    fn video(media: &[u8]) -> Vec<(u64, Vec<u8>)> {
        let video = fields(media)
            .unwrap()
            .into_iter()
            .find(|field| field.number == VIDEO)
            .unwrap();
        let Content::Bytes(video) = video.content else {
            panic!("no message")
        };
        fields(video)
            .unwrap()
            .into_iter()
            .map(|setting| (setting.number, setting.whole.to_vec()))
            .collect()
    }

    fn payload_types(media: &[u8]) -> Vec<u64> {
        let Content::Bytes(video) = fields(media)
            .unwrap()
            .into_iter()
            .find(|field| field.number == VIDEO)
            .unwrap()
            .content
        else {
            panic!("no message")
        };
        fields(video)
            .unwrap()
            .iter()
            .filter_map(|setting| codec(setting).unwrap())
            .collect()
    }

    #[test]
    fn the_offer_names_h264_alone() {
        let (_, media) = open(&h264_offer("call", &caller(), SSRC).unwrap());
        assert_eq!(payload_types(&media), [u64::from(H264)]);
    }

    #[test]
    fn all_else_is_what_idevice_offers() {
        let stock = build_screen_video_offer("call", &caller(), SSRC).unwrap();
        let (stock, both) = open(&stock);
        let (ours, one) = open(&h264_offer("call", &caller(), SSRC).unwrap());
        assert_eq!(ours, stock);

        let mut expected = video(&both);
        let codecs: Vec<usize> = (0..expected.len())
            .filter(|&index| expected[index].0 == CODEC)
            .collect();
        assert_eq!(codecs.len(), 2);
        expected.remove(codecs[1]);
        assert_eq!(video(&one), expected);

        // Field 13 is the time, which moves between the two.
        let others = |media: &[u8]| -> Vec<Vec<u8>> {
            let kept = |field: &Field| ![VIDEO, 13].contains(&field.number);
            let fields = fields(media).unwrap().into_iter().filter(kept);
            fields.map(|field| field.whole.to_vec()).collect()
        };
        assert_eq!(others(&one), others(&both));
    }

    #[test]
    fn an_unexpected_blob_is_refused() {
        // No video at all, a video setting without codecs, and bytes that end early.
        assert!(without_hevc(&[0x08, 0x01]).is_err());
        assert!(without_hevc(&[0x2a, 0x02, 0x08, 0x01]).is_err());
        assert!(without_hevc(&[0x2a, 0x05, 0x08]).is_err());
        assert!(without_hevc(&[0x80]).is_err());
        assert!(without_hevc(&[0x0d, 0, 0, 0, 0]).is_err());
        assert!(
            without_hevc(&[
                0x08, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 1
            ])
            .is_err()
        );
    }

    #[test]
    fn numbers_survive_a_round_trip() {
        for value in [0, 1, 0x7f, 0x80, 300, u64::from(u32::MAX), u64::MAX] {
            let mut bytes = Vec::new();
            write_number(&mut bytes, value);
            let mut rest = bytes.as_slice();
            assert_eq!(read_number(&mut rest).unwrap(), value);
            assert!(rest.is_empty());
        }
    }
}
