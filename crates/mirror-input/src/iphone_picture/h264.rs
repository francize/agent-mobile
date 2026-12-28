//! Puts the phone's H.264 packets back together (RFC 6184), as a stream that every player reads.
//!
//! The phone does two things its own way. The parameter sets come in a packet that starts with 0x92 and
//! holds an MP4 `avc1` box. And there is usually one key picture, at the start, so after a lost packet
//! nothing can be shown until the phone was asked for another one.

use idevice::core_device::RtpPacket;

const START: [u8; 4] = [0, 0, 0, 1];

const KEY_SLICE: u8 = 5;
const SPS: u8 = 7;
const PPS: u8 = 8;
const PARAMETER_SETS: u8 = 18;
const SEVERAL: u8 = 24;
const FRAGMENT: u8 = 28;

/// One picture, with start codes. A key picture has its parameter sets in front.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Shot {
    pub key: bool,
    pub data: Vec<u8>,
}

/// What the phone says about its encoder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Format {
    pub width: u16,
    pub height: u16,
    pub profile: u8,
    pub level: u8,
    /// Both with start codes.
    sets: Vec<u8>,
}

#[derive(Debug, Default)]
pub(super) struct Unpacker {
    format: Option<Format>,
    next: Option<u16>,
    timestamp: Option<u32>,
    picture: Vec<u8>,
    key: bool,
    /// Inside a unit that is spread over several packets.
    open: bool,
    /// The picture misses something.
    damaged: bool,
    /// Every picture builds on the one before, so after damage only a key picture helps.
    follows: bool,
    pub lost: u32,
    /// Packets of a kind that is not handled here.
    pub unknown: u32,
}

impl Unpacker {
    pub fn format(&self) -> Option<&Format> {
        self.format.as_ref()
    }

    /// Nothing can be shown until a key picture comes.
    pub fn needs_key(&self) -> bool {
        !self.follows || self.damaged
    }

    /// The pictures that this packet completes: none, one, or two if the last one had no end mark.
    pub fn push(&mut self, packet: &RtpPacket) -> Vec<Shot> {
        let missing = self
            .next
            .map_or(0, |next| packet.sequence_number.wrapping_sub(next));
        if missing > u16::MAX / 2 {
            return Vec::new(); // Late or sent twice.
        }
        self.next = Some(packet.sequence_number.wrapping_add(1));
        let mut shots = Vec::new();
        if missing > 0 {
            self.lost += u32::from(missing);
            self.damaged = true;
        }
        if self.timestamp.is_some_and(|last| last != packet.timestamp) {
            shots.extend(self.finish());
            // Which of the two pictures the lost packets belonged to is unknown.
            self.damaged = missing > 0;
        }
        self.timestamp = Some(packet.timestamp);
        self.unpack(packet.payload);
        if packet.marker {
            shots.extend(self.finish());
            self.timestamp = None;
        }
        shots
    }

    fn unpack(&mut self, payload: &[u8]) {
        let [first, rest @ ..] = payload else {
            return;
        };
        let kind = first & 0x1f;
        if kind != FRAGMENT {
            self.close();
        }
        match kind {
            PARAMETER_SETS => match Format::read(payload) {
                Some(format) => self.format = Some(format),
                None => self.unknown += 1,
            },
            SEVERAL => self.unpack_several(rest),
            FRAGMENT => self.unpack_fragment(*first, rest),
            1..=23 => self.add(payload),
            _ => self.unknown += 1,
        }
    }

    fn unpack_several(&mut self, mut rest: &[u8]) {
        while let Some((length, after)) = rest.split_first_chunk::<2>() {
            let length = usize::from(u16::from_be_bytes(*length));
            let Some((unit, after)) = after.split_at_checked(length) else {
                self.damaged = true;
                return;
            };
            self.add(unit);
            rest = after;
        }
        self.damaged |= !rest.is_empty();
    }

    fn unpack_fragment(&mut self, indicator: u8, rest: &[u8]) {
        let [header, body @ ..] = rest else {
            self.damaged = true;
            return;
        };
        if header & 0x80 != 0 {
            self.close();
            self.add(&[indicator & 0xe0 | header & 0x1f]);
            self.open = true;
        } else if !self.open {
            self.damaged = true;
            return;
        }
        self.picture.extend_from_slice(body);
        if header & 0x40 != 0 {
            self.open = false;
        }
    }

    fn add(&mut self, unit: &[u8]) {
        let Some(first) = unit.first() else {
            return;
        };
        self.key |= first & 0x1f == KEY_SLICE;
        self.picture.extend_from_slice(&START);
        self.picture.extend_from_slice(unit);
    }

    fn close(&mut self) {
        self.damaged |= self.open;
        self.open = false;
    }

    fn finish(&mut self) -> Option<Shot> {
        self.close();
        let picture = std::mem::take(&mut self.picture);
        let key = std::mem::take(&mut self.key);
        let damaged = std::mem::take(&mut self.damaged);
        if damaged {
            self.follows = false;
            return None;
        }
        if picture.is_empty() || !(key || self.follows) {
            return None;
        }
        self.follows = true;
        let sets = self.format.as_ref().filter(|_| key);
        let mut data = sets.map_or_else(Vec::new, |format| format.sets.clone());
        data.extend_from_slice(&picture);
        Some(Shot { key, data })
    }
}

impl Format {
    /// Reads the `avc1` box, wherever in the packet it starts (ISO/IEC 14496-12 and -15).
    fn read(packet: &[u8]) -> Option<Self> {
        let entry = after(packet, b"avc1")?;
        let width = u16::from_be_bytes(*entry.get(24..)?.first_chunk()?);
        let height = u16::from_be_bytes(*entry.get(26..)?.first_chunk()?);
        let record = after(entry.get(78..)?, b"avcC")?;
        let [1, profile, _, level, _, rest @ ..] = record else {
            return None;
        };
        let mut sets = Vec::new();
        let rest = read_sets(rest, 0x1f, SPS, &mut sets)?;
        read_sets(rest, 0xff, PPS, &mut sets)?;
        Some(Self {
            width,
            height,
            profile: *profile,
            level: *level,
            sets,
        })
    }
}

fn after<'a>(bytes: &'a [u8], name: &[u8; 4]) -> Option<&'a [u8]> {
    let at = bytes.windows(4).position(|window| window == name)?;
    bytes.get(at + 4..)
}

/// A count, then as many units with their length in front. Returns what follows.
fn read_sets<'a>(bytes: &'a [u8], mask: u8, kind: u8, sets: &mut Vec<u8>) -> Option<&'a [u8]> {
    let (count, mut rest) = bytes.split_first()?;
    let count = count & mask;
    for _ in 0..count {
        let (length, after) = rest.split_first_chunk::<2>()?;
        let (unit, after) = after.split_at_checked(u16::from_be_bytes(*length).into())?;
        if unit.first()? & 0x1f != kind {
            return None;
        }
        sets.extend_from_slice(&START);
        sets.extend_from_slice(unit);
        rest = after;
    }
    (count > 0).then_some(rest)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    const THE_SPS: &[u8] = &[0x67, 0x64, 0x00, 0x33, 0xaa];
    const THE_PPS: &[u8] = &[0x68, 0xee, 0x3c];

    /// The packet with the parameter sets, the way the phone sends it.
    pub fn parameter_sets(width: u16, height: u16) -> Vec<u8> {
        let mut record = vec![1, 0x64, 0x00, 0x33, 0xff, 0xe1];
        record.extend((THE_SPS.len() as u16).to_be_bytes());
        record.extend(THE_SPS);
        record.push(1);
        record.extend((THE_PPS.len() as u16).to_be_bytes());
        record.extend(THE_PPS);

        let mut entry = vec![0; 78];
        entry[24..26].copy_from_slice(&width.to_be_bytes());
        entry[26..28].copy_from_slice(&height.to_be_bytes());
        entry.extend(boxed(b"avcC", &record));

        let mut packet = vec![0x92, 0, 0, 0];
        packet.extend(boxed(b"avc1", &entry));
        packet
    }

    fn boxed(name: &[u8; 4], content: &[u8]) -> Vec<u8> {
        let mut bytes = (content.len() as u32 + 8).to_be_bytes().to_vec();
        bytes.extend(name);
        bytes.extend(content);
        bytes
    }

    fn units(units: &[&[u8]]) -> Vec<u8> {
        units
            .iter()
            .flat_map(|unit| [&START, *unit].concat())
            .collect()
    }

    /// Numbers the packets the way the phone does.
    #[derive(Default)]
    struct Phone {
        unpacker: Unpacker,
        sequence: u16,
    }

    impl Phone {
        fn started() -> Self {
            let mut phone = Self::default();
            assert_eq!(phone.send(0, false, &parameter_sets(1328, 2896)), []);
            assert_eq!(phone.send(0, true, &[0x65, 1]).len(), 1);
            phone
        }

        fn send(&mut self, timestamp: u32, marker: bool, payload: &[u8]) -> Vec<Shot> {
            let sequence = self.sequence;
            self.sequence = sequence.wrapping_add(1);
            self.send_as(sequence, timestamp, marker, payload)
        }

        fn send_as(
            &mut self,
            number: u16,
            timestamp: u32,
            marker: bool,
            payload: &[u8],
        ) -> Vec<Shot> {
            let mut bytes = vec![0x80, 123 | u8::from(marker) << 7];
            bytes.extend(number.to_be_bytes());
            bytes.extend(timestamp.to_be_bytes());
            bytes.extend([0, 0, 0, 7]);
            bytes.extend(payload);
            self.unpacker.push(&RtpPacket::parse(&bytes).unwrap())
        }

        fn lose(&mut self) {
            self.sequence = self.sequence.wrapping_add(1);
        }
    }

    fn picture(key: bool, data: Vec<u8>) -> Vec<Shot> {
        vec![Shot { key, data }]
    }

    #[test]
    fn a_key_picture_carries_the_parameter_sets() {
        let mut phone = Phone::default();
        assert_eq!(phone.send(0, false, &parameter_sets(1328, 2896)), []);
        let expected = units(&[THE_SPS, THE_PPS, &[0x65, 1, 2]]);
        assert_eq!(phone.send(0, true, &[0x65, 1, 2]), picture(true, expected));
        assert_eq!(
            phone.send(9, true, &[0x41, 3]),
            picture(false, units(&[&[0x41, 3]]))
        );
        let format = phone.unpacker.format().unwrap();
        assert_eq!((format.width, format.height), (1328, 2896));
        assert_eq!((format.profile, format.level), (0x64, 0x33));
    }

    #[test]
    fn a_unit_can_be_spread_over_packets() {
        let mut phone = Phone::started();
        assert_eq!(phone.send(1, false, &[0x7c, 0x85, 1, 2]), []);
        assert_eq!(phone.send(1, false, &[0x7c, 0x05, 3]), []);
        let whole = units(&[THE_SPS, THE_PPS, &[0x65, 1, 2, 3, 4]]);
        assert_eq!(phone.send(1, true, &[0x7c, 0x45, 4]), picture(true, whole));
    }

    #[test]
    fn a_packet_can_hold_several_units() {
        let mut phone = Phone::started();
        let both = [0x18, 0, 2, 0x41, 1, 0, 3, 0x41, 2, 3];
        let expected = units(&[&[0x41, 1], &[0x41, 2, 3]]);
        assert_eq!(phone.send(1, true, &both), picture(false, expected));
    }

    #[test]
    fn a_picture_of_several_slices_ends_at_the_mark() {
        let mut phone = Phone::started();
        assert_eq!(phone.send(1, false, &[0x41, 1]), []);
        let expected = units(&[&[0x41, 1], &[0x41, 2]]);
        assert_eq!(phone.send(1, true, &[0x41, 2]), picture(false, expected));
    }

    #[test]
    fn a_new_time_also_ends_a_picture() {
        let mut phone = Phone::started();
        assert_eq!(phone.send(1, false, &[0x41, 1]), []);
        let shots = phone.send(2, true, &[0x41, 2]);
        let expected = [units(&[&[0x41, 1]]), units(&[&[0x41, 2]])];
        assert_eq!(
            shots
                .iter()
                .map(|shot| shot.data.clone())
                .collect::<Vec<_>>(),
            expected
        );
    }

    #[test]
    fn nothing_is_shown_before_the_first_key_picture() {
        let mut phone = Phone::default();
        assert_eq!(phone.send(0, true, &[0x41, 1]), []);
        assert!(phone.unpacker.needs_key());
        assert_eq!(phone.send(1, true, &[0x65, 1]).len(), 1);
        assert!(!phone.unpacker.needs_key());
    }

    #[test]
    fn after_a_loss_only_a_key_picture_helps() {
        let mut phone = Phone::started();
        assert_eq!(phone.send(1, false, &[0x7c, 0x81, 1]), []);
        phone.lose();
        assert_eq!(phone.send(1, true, &[0x7c, 0x41, 3]), []);
        assert!(phone.unpacker.needs_key());
        assert_eq!(phone.send(2, true, &[0x41, 1]), []);
        assert_eq!(phone.send(3, true, &[0x65, 1]).len(), 1);
        assert_eq!(phone.send(4, true, &[0x41, 1]).len(), 1);
        assert_eq!(phone.unpacker.lost, 1);
    }

    #[test]
    fn a_whole_picture_can_be_lost() {
        let mut phone = Phone::started();
        phone.lose();
        phone.lose();
        assert_eq!(phone.send(3, true, &[0x41, 1]), []);
        assert_eq!(phone.send(4, true, &[0x41, 1]), []);
        assert_eq!(phone.unpacker.lost, 2);
    }

    #[test]
    fn late_and_repeated_packets_change_nothing() {
        let mut phone = Phone::started();
        assert_eq!(phone.send_as(0, 0, false, &[0x65, 9]), []);
        assert_eq!(phone.send_as(1, 0, true, &[0x65, 9]), []);
        assert_eq!(phone.send(1, true, &[0x41, 1]).len(), 1);
        assert_eq!(phone.unpacker.lost, 0);
    }

    #[test]
    fn the_packet_numbers_start_over() {
        let mut phone = Phone {
            sequence: u16::MAX - 1,
            ..Default::default()
        };
        for time in 0..4 {
            assert_eq!(phone.send(time, true, &[0x65, 1]).len(), 1);
        }
        assert_eq!(phone.unpacker.lost, 0);
    }

    #[test]
    fn new_parameter_sets_replace_the_old_ones() {
        let mut phone = Phone::started();
        assert_eq!(phone.send(1, false, &parameter_sets(640, 1392)), []);
        assert_eq!(phone.unpacker.format().unwrap().width, 640);
    }

    #[test]
    fn broken_packets_are_counted_and_never_shown() {
        let mut phone = Phone::started();
        assert_eq!(phone.send(1, false, &[]), []);
        assert_eq!(phone.send(1, false, &[0x92, 1, 2]), []);
        assert_eq!(phone.send(1, false, &[0x7f, 1]), []);
        assert_eq!(phone.unpacker.unknown, 2);
        // Says that a unit of 9 bytes follows, and has 1.
        assert_eq!(phone.send(1, true, &[0x18, 0, 9, 0x41]), []);
        assert!(phone.unpacker.needs_key());
    }

    #[test]
    fn a_cut_parameter_packet_is_refused_at_every_length() {
        let whole = parameter_sets(1328, 2896);
        assert!(Format::read(&whole).is_some());
        for length in 0..whole.len() {
            assert_eq!(Format::read(&whole[..length]), None, "{length} bytes");
        }
    }
}
