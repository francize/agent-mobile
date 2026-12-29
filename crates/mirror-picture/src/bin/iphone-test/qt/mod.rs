//! QuickTime USB framing and handshake. Protocol references and licenses in NOTICE.md.
//! A packet/atom is its inclusive little-endian size, reversed FourCC, then its body.
mod config;
mod identity;
#[cfg(windows)]
mod usb;
mod video;
#[cfg(windows)]
pub(super) use usb::{bind, filter_status, maintenance, probe, probe_filter, run};

use anyhow::{Context, Result, ensure};
use std::time::Instant;

const MAX: usize = 16 * 1024 * 1024;
type Tag = [u8; 4];

fn atom(tag: &Tag, fields: &[&[u8]]) -> Vec<u8> {
    let mut out = vec![0; 4];
    out.extend(tag.iter().rev());
    for field in fields {
        out.extend_from_slice(field);
    }
    let size = (out.len() as u32).to_le_bytes();
    out[..4].copy_from_slice(&size);
    out
}

fn ping() -> Vec<u8> {
    atom(b"ping", &[&(1u64 << 32).to_le_bytes()])
}

fn tag(data: &[u8]) -> Result<Tag> {
    let mut t = *data.first_chunk::<4>().context("short tag")?;
    t.reverse();
    Ok(t)
}

fn size(data: &[u8]) -> Result<usize> {
    let n = u32::from_le_bytes(*data.first_chunk().context("short size")?) as usize;
    ensure!((8..=MAX).contains(&n), "invalid QuickTime packet size {n}");
    Ok(n)
}

fn take<'a>(data: &mut &'a [u8]) -> Result<(Tag, &'a [u8])> {
    let n = size(data)?;
    let (packet, rest) = data.split_at_checked(n).context("truncated atom")?;
    *data = rest;
    Ok((tag(&packet[4..])?, &packet[8..]))
}

fn dictionary(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, value) in entries {
        body.extend(atom(b"keyv", &[&atom(b"strk", &[name.as_bytes()]), value]));
    }
    atom(b"dict", &[&body])
}

fn number(n: f64) -> Vec<u8> {
    atom(b"nmbv", &[&[6], &n.to_le_bytes()])
}
fn zero() -> Vec<u8> {
    atom(b"nmbv", &[&[3, 0, 0, 0, 0]])
}

fn display() -> Vec<u8> {
    dictionary(&[
        ("Valeria", atom(b"bulv", &[&[1]])),
        ("HEVCDecoderSupports444", atom(b"bulv", &[&[0]])),
        (
            "DisplaySize",
            dictionary(&[("Width", number(1920.)), ("Height", number(1200.))]),
        ),
    ])
}

fn audio() -> Vec<u8> {
    // Set up the required clock, then discard audio without ever playing or saving it.
    let rate = 48000f64.to_le_bytes();
    let mut pcm = rate.to_vec();
    pcm.extend(b"mcpl");
    for n in [12u32, 4, 1, 4, 2, 16, 0] {
        pcm.extend(n.to_le_bytes());
    }
    pcm.extend(rate);
    pcm.extend(rate);
    dictionary(&[
        ("BufferAheadInterval", number(0.07300000000000001)),
        ("deviceUID", atom(b"strv", &[b"Valeria"])),
        ("ScreenLatency", number(0.04)),
        ("formats", atom(b"datv", &[&pcm])),
        ("EDIDAC3Support", zero()),
        ("deviceName", atom(b"strv", &[b"Valeria"])),
    ])
}

fn message(id: u64, kind: &Tag, body: &[u8]) -> Vec<u8> {
    atom(
        b"asyn",
        &[
            &id.to_le_bytes(),
            &u32::from_be_bytes(*kind).to_le_bytes(),
            body,
        ],
    )
}

fn reference(data: &[u8]) -> Result<u64> {
    Ok(u64::from_le_bytes(
        *data.first_chunk().context("short clock reference")?,
    ))
}

#[derive(Default)]
struct Session {
    pending: Vec<u8>,
    audio: Option<u64>,
    video: Option<u64>,
    clock: Option<Instant>,
    format: Option<video::Avc>,
    stopping: bool,
    releases: u8,
}

impl Session {
    fn push(
        &mut self,
        bytes: &[u8],
        mut send: impl FnMut(&[u8]) -> Result<()>,
        mut picture: impl FnMut(Vec<u8>) -> Result<()>,
    ) -> Result<()> {
        let mut pending = std::mem::take(&mut self.pending);
        pending.extend_from_slice(bytes);
        let mut rest = &pending[..];
        while rest.len() >= 4 && size(rest)? <= rest.len() {
            let (kind, body) = take(&mut rest)?;
            match &kind {
                b"ping" => send(&ping())?,
                b"sync" => self.sync(body, &mut send)?,
                b"asyn" => {
                    let command = tag(body.get(8..).context("short async")?)?;
                    match &command {
                        b"feed" if !self.stopping => {
                            let id = self.video.context("video before CVRP")?;
                            send(&message(id, b"need", &[]))?;
                            if let Some(data) = video::sample(&body[12..], &mut self.format)? {
                                picture(data)?;
                            }
                        }
                        b"rels" if self.stopping => self.releases = self.releases.saturating_add(1),
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        pending.drain(..pending.len() - rest.len());
        self.pending = pending;
        Ok(())
    }

    fn sync(&mut self, body: &[u8], send: &mut impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
        ensure!(body.len() >= 20, "short sync");
        let clock = reference(body)?;
        let correlation = &body[12..20];
        let reply = |bytes: &[u8]| atom(b"rply", &[correlation, &[0; 4], bytes]);
        let payload = &body[20..];
        match &tag(&body[8..])? {
            b"cwpa" => {
                let id = reference(payload)?;
                self.audio = Some(id);
                let offer = message(1, b"hpd1", &display());
                send(&offer)?;
                send(&offer)?;
                send(&reply(&id.wrapping_add(1000).to_le_bytes()))?;
                send(&message(id, b"hpa1", &audio()))
            }
            b"cvrp" => {
                let id = reference(payload)?;
                self.video = Some(id);
                if let Some(info) = video::initial(&payload[8..])? {
                    self.format = Some(info);
                }
                send(&message(id, b"need", &[]))?;
                send(&reply(&id.wrapping_add(0x1000af).to_le_bytes()))
            }
            b"clok" => {
                self.clock = Some(Instant::now());
                send(&reply(&clock.wrapping_add(0x10000).to_le_bytes()))
            }
            b"time" => {
                let ns = self
                    .clock
                    .get_or_insert_with(Instant::now)
                    .elapsed()
                    .as_nanos() as u64;
                let mut time = ns.to_le_bytes().to_vec();
                time.extend(1_000_000_000u32.to_le_bytes());
                time.extend(1u32.to_le_bytes());
                time.extend([0; 8]);
                send(&reply(&time))
            }
            b"afmt" => send(&reply(&dictionary(&[("Error", zero())]))),
            b"skew" => send(&reply(&48000f64.to_le_bytes())),
            b"go! " | b"stop" => send(&reply(&[0; 4])),
            _ => Ok(()),
        }
    }

    // Count wire acknowledgments only. They do not prove that USBMux is back.
    fn expected_releases(&self, graceful: bool) -> u8 {
        if graceful && self.audio.is_some() && self.video.is_some() {
            2
        } else {
            1
        }
    }

    fn stop(&mut self, mut send: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
        self.stopping = true;
        let audio = self
            .audio
            .map(|id| send(&message(id, b"hpa0", &[])))
            .transpose();
        send(&message(1, b"hpd0", &[]))?;
        audio?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sync(kind: &Tag) -> Vec<u8> {
        atom(
            b"sync",
            &[
                &1u64.to_le_bytes(),
                &u32::from_be_bytes(*kind).to_le_bytes(),
                &7u64.to_le_bytes(),
                &10u64.to_le_bytes(),
            ],
        )
    }

    fn sample() -> Vec<u8> {
        let avcc = atom(
            b"datv",
            &[&[1, 100, 0, 51, 255, 225, 0, 2, 103, 1, 1, 0, 2, 104, 2]],
        );
        let pair =
            |key: u16, body: &[u8]| atom(b"keyv", &[&atom(b"idxk", &[&key.to_le_bytes()]), body]);
        let nested = atom(b"dict", &[&pair(105, &avcc)]);
        let fields = atom(
            b"fdsc",
            &[
                &atom(b"codc", &[b"1cva"]),
                &atom(b"extn", &[&pair(49, &nested)]),
            ],
        );
        let data = atom(b"sdat", &[&[0, 0, 0, 2, 101, 3]]);
        message(10, b"feed", &atom(b"sbuf", &[&data, &fields]))
    }

    #[test]
    fn startup_ping_wire_format() {
        assert_eq!(
            ping(),
            [16, 0, 0, 0, b'g', b'n', b'i', b'p', 0, 0, 0, 0, 1, 0, 0, 0]
        );
    }

    #[test]
    fn fragments_handshake_and_parameter_sets() {
        let input = [
            atom(b"ping", &[&[0; 8]]),
            sync(b"cwpa"),
            sync(b"cvrp"),
            sample(),
        ]
        .concat();
        for step in [1, 7, 64, input.len()] {
            let mut session = Session::default();
            let mut out = Vec::new();
            let mut frames = Vec::new();
            for chunk in input.chunks(step) {
                session
                    .push(
                        chunk,
                        |p| {
                            out.push(p.to_vec());
                            Ok(())
                        },
                        |p| {
                            frames.push(p);
                            Ok(())
                        },
                    )
                    .unwrap();
            }
            assert_eq!(&out[0][4..8], b"gnip");
            assert_eq!(&out[1][16..20], b"1dph");
            assert_eq!(out[1], out[2]);
            assert_eq!(&out[3][8..16], &7u64.to_le_bytes());
            assert_eq!(&out[4][16..20], b"1aph");
            assert_eq!(out[5], message(10, b"need", &[]));
            assert_eq!(out[5], out[7]);
            assert_eq!(
                frames,
                [vec![
                    0, 0, 0, 1, 103, 1, 0, 0, 0, 1, 104, 2, 0, 0, 0, 1, 101, 3
                ]]
            );
            session
                .stop(|p| {
                    out.push(p.to_vec());
                    Ok(())
                })
                .unwrap();
            assert_eq!(out[8], message(10, b"hpa0", &[]));
            assert_eq!(out[9], message(1, b"hpd0", &[]));
            session
                .push(&message(1, b"rels", &[]), |_| Ok(()), |_| Ok(()))
                .unwrap();
            assert_eq!(session.releases, session.expected_releases(false));
            assert_eq!(session.expected_releases(true), 2);
            let second = message(2, b"rels", &[]);
            for bytes in second.chunks(3) {
                session.push(bytes, |_| Ok(()), |_| Ok(())).unwrap();
            }
            assert_eq!(session.releases, session.expected_releases(true));
            session.audio = None;
            assert_eq!(session.expected_releases(true), 1);
        }
    }

    #[test]
    fn quicktime_to_annex_b_round_trip() {
        // Wrap the repository's synthetic Apple-encoded clip as one CVRP and six FEEDs.
        let clip = include_bytes!("../../../../clips/small.h264");
        let mut starts: Vec<_> = clip
            .windows(4)
            .enumerate()
            .filter_map(|(i, b)| (b == [0, 0, 0, 1]).then_some(i))
            .collect();
        starts.push(clip.len());
        let units: Vec<_> = starts.windows(2).map(|w| &clip[w[0] + 4..w[1]]).collect();
        let mut avcc = vec![1, units[0][1], units[0][2], units[0][3], 255, 225];
        for (i, nal) in units[..2].iter().enumerate() {
            if i == 1 {
                avcc.push(1);
            }
            avcc.extend((nal.len() as u16).to_be_bytes());
            avcc.extend_from_slice(nal);
        }
        let pair =
            |key: u16, body: &[u8]| atom(b"keyv", &[&atom(b"idxk", &[&key.to_le_bytes()]), body]);
        let nested = atom(b"dict", &[&pair(105, &atom(b"datv", &[&avcc]))]);
        let fields = atom(b"fdsc", &[&atom(b"extn", &[&pair(49, &nested)])]);
        let info = dictionary(&[("FormatDescription", fields)]);
        let mut cvrp = sync(b"cvrp");
        cvrp.extend(info);
        let size = cvrp.len() as u32;
        cvrp[..4].copy_from_slice(&size.to_le_bytes());
        let mut s = Session::default();
        s.push(&cvrp, |_| Ok(()), |_| unreachable!()).unwrap();
        let mut data = Vec::new();
        let mut frames = Vec::new();
        for unit in &units[2..] {
            data.extend((unit.len() as u32).to_be_bytes());
            data.extend_from_slice(unit);
            if matches!(unit[0] & 31, 1 | 5) {
                let feed = message(10, b"feed", &atom(b"sbuf", &[&atom(b"sdat", &[&data])]));
                for chunk in feed.chunks(512) {
                    s.push(
                        chunk,
                        |_| Ok(()),
                        |frame| {
                            frames.push(frame);
                            Ok(())
                        },
                    )
                    .unwrap();
                }
                data.clear();
            }
        }
        assert_eq!(frames.len(), 6);
        assert_eq!(frames.concat(), clip);
        #[cfg(windows)]
        {
            let mut decoder = mirror_picture::Decoder::new().unwrap();
            for frame in frames {
                let decoded = decoder.decode(&frame).unwrap();
                assert_eq!(decoded.len(), 1);
                assert_eq!((decoded[0].width, decoded[0].height), (640, 1392));
            }
        }
    }

    #[test]
    fn rejects_bad_lengths_and_missing_format() {
        for malformed in [
            vec![0; 4],
            vec![255; 4],
            atom(b"sync", &[]),
            sample(),
            message(1, b"feed", &atom(b"sbuf", &[&atom(b"sdat", &[&[1]])])),
        ] {
            let mut s = Session::default();
            assert!(s.push(&malformed, |_| Ok(()), |_| Ok(())).is_err());
        }
    }
}
