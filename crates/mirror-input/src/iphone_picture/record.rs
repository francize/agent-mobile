//! Takes in the packets of a running stream, keeps the phone sending, and notes what came.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{self, Write};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use idevice::core_device::{
    ReportBlock, RtpPacket, build_keyframe_request, build_liveness, is_rtcp,
};
use idevice::tcp::adapter::UdpDatagram;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep_until, timeout};

use super::h264::{Format, Shot, Unpacker};
use super::offer::{H264, HEVC};

/// The phone stops after 20 seconds without one.
const REPORT_EVERY: Duration = Duration::from_secs(1);
/// A still screen sends no pictures, but always a report every second.
const SILENCE: Duration = Duration::from_secs(10);
const KEY_REQUEST_EVERY: Duration = Duration::from_secs(2);
const SEND: Duration = Duration::from_secs(3);

/// The socket in the tunnel, or a test.
pub(super) trait Wire {
    fn receive(&self) -> impl Future<Output = io::Result<UdpDatagram>> + Send;
    fn send(&self, port: u16, data: Vec<u8>) -> impl Future<Output = io::Result<()>> + Send;
}

/// `packets` keeps all that came, each with its length in front, to look again without the phone.
pub(super) struct Files<W, P = W> {
    pub video: W,
    pub packets: P,
}

pub(super) struct Recorder {
    ours: u32,
    started: Instant,
    unpacker: Unpacker,
    phone: Option<Phone>,
    payload_types: BTreeMap<u8, u32>,
    pictures: u32,
    keys: u32,
    video_bytes: u64,
    first_picture: Option<Duration>,
    last_picture: Option<Duration>,
    longest_pause: Duration,
    formats: Vec<Format>,
    asked: Option<Instant>,
    requests: u8,
    /// How long the phone took for the key picture that was asked for on purpose.
    trial: Trial,
    preview: bool,
    resync: bool,
}

/// Where the packets come from, and the last one's number.
struct Phone {
    port: u16,
    source: u32,
    highest: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trial {
    NotYet,
    Asked(Instant),
    Answered(Duration),
}

impl Recorder {
    pub fn new(ours: u32) -> Self {
        Self {
            ours,
            started: Instant::now(),
            unpacker: Unpacker::default(),
            phone: None,
            payload_types: BTreeMap::new(),
            pictures: 0,
            keys: 0,
            video_bytes: 0,
            first_picture: None,
            last_picture: None,
            longest_pause: Duration::ZERO,
            formats: Vec::new(),
            asked: None,
            requests: 0,
            trial: Trial::NotYet,
            preview: false,
            resync: false,
        }
    }

    pub fn preview(ours: u32) -> Self {
        Self {
            preview: true,
            ..Self::new(ours)
        }
    }

    pub fn ours(&self) -> u32 {
        self.ours
    }

    /// Until `length` is over. Can be dropped at any time, and the report still holds.
    pub async fn run<W: Write>(
        &mut self,
        wire: &impl Wire,
        length: Duration,
        files: &mut Files<W, impl Write>,
    ) -> Result<()> {
        self.started = Instant::now();
        let end = self.started + length;
        let try_a_key_at = self.started + length / 2;
        let mut heard = self.started;
        let mut report = interval(REPORT_EVERY);
        report.set_missed_tick_behavior(MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = sleep_until(end) => return Ok(()),
                () = sleep_until(heard + SILENCE) => {
                    bail!("the phone has sent nothing for {} seconds", SILENCE.as_secs());
                }
                _ = report.tick() => {
                    self.report_back(wire).await?;
                    // A still phone may send only reports after the last picture was dropped.
                    if self.resync {
                        self.ask_for_key(wire).await?;
                    }
                },
                () = sleep_until(try_a_key_at), if !self.preview && self.trial == Trial::NotYet => {
                    self.trial = Trial::Asked(Instant::now());
                    self.ask_for_key(wire).await?;
                }
                datagram = wire.receive() => {
                    heard = Instant::now();
                    self.take(&datagram.context("the tunnel closed")?, files)?;
                    if self.resync || (self.pictures > 0 && self.unpacker.needs_key()) {
                        self.ask_for_key(wire).await?;
                    }
                }
            }
        }
    }

    fn take<W: Write>(
        &mut self,
        datagram: &UdpDatagram,
        files: &mut Files<W, impl Write>,
    ) -> Result<()> {
        let bytes = &datagram.data;
        files
            .packets
            .write_all(&u32::try_from(bytes.len())?.to_be_bytes())?;
        files.packets.write_all(bytes)?;
        if is_rtcp(bytes) {
            return Ok(());
        }
        let Some(packet) = RtpPacket::parse(bytes) else {
            return Ok(());
        };
        *self.payload_types.entry(packet.payload_type).or_default() += 1;
        if packet.payload_type != H264 {
            return Ok(());
        }
        self.note_phone(datagram.source_port, &packet);
        for shot in self.unpacker.push(&packet) {
            // After dropping a reference picture, only an IDR can restart the decoder.
            if self.resync && !shot.key {
                continue;
            }
            match files.video.write_all(&shot.data) {
                Ok(()) => self.resync = false,
                Err(err) if self.preview && err.kind() == io::ErrorKind::WouldBlock => {
                    self.resync = true;
                    continue;
                }
                Err(err) => return Err(err.into()),
            }
            self.note_picture(&shot);
        }
        let format = self.unpacker.format();
        if let Some(format) = format.filter(|format| self.formats.last() != Some(format)) {
            self.formats.push(format.clone());
        }
        Ok(())
    }

    fn note_phone(&mut self, port: u16, packet: &RtpPacket) {
        let number = packet.sequence_number;
        let before = self
            .phone
            .as_ref()
            .filter(|phone| phone.source == packet.ssrc);
        let highest = before.map_or(u32::from(number), |phone| {
            let ahead = number.wrapping_sub(phone.highest as u16);
            let ahead = if ahead > u16::MAX / 2 { 0 } else { ahead };
            phone.highest.wrapping_add(ahead.into())
        });
        self.phone = Some(Phone {
            port,
            source: packet.ssrc,
            highest,
        });
    }

    fn note_picture(&mut self, shot: &Shot) {
        let now = self.started.elapsed();
        self.first_picture.get_or_insert(now);
        let pause = now - self.last_picture.unwrap_or(now);
        self.longest_pause = self.longest_pause.max(pause);
        self.last_picture = Some(now);
        self.pictures += 1;
        self.keys += u32::from(shot.key);
        self.video_bytes += shot.data.len() as u64;
        if let Trial::Asked(at) = self.trial
            && shot.key
        {
            self.trial = Trial::Answered(at.elapsed());
        }
    }

    async fn report_back(&self, wire: &impl Wire) -> Result<()> {
        let Some(phone) = &self.phone else {
            return Ok(());
        };
        let data = build_liveness(self.ours, &self.name(), &[self.block(phone)]);
        send(wire, phone.port, data).await
    }

    async fn ask_for_key(&mut self, wire: &impl Wire) -> Result<()> {
        let recently = self
            .asked
            .is_some_and(|at| at.elapsed() < KEY_REQUEST_EVERY);
        let Some(phone) = self.phone.as_ref().filter(|_| !recently) else {
            return Ok(());
        };
        let blocks = [self.block(phone)];
        let name = self.name();
        let data = build_keyframe_request(self.ours, &name, phone.source, &blocks, self.requests);
        send(wire, phone.port, data).await?;
        self.requests = self.requests.wrapping_add(1);
        self.asked = Some(Instant::now());
        Ok(())
    }

    fn name(&self) -> String {
        format!("{:08x}@agent-mobile", self.ours)
    }

    fn block(&self, phone: &Phone) -> ReportBlock {
        ReportBlock {
            source_ssrc: phone.source,
            cumulative_lost: self.unpacker.lost,
            highest_seq: phone.highest,
            ..Default::default()
        }
    }

    /// The phone kept to H.264, and there is something to look at.
    pub fn worked(&self) -> bool {
        self.pictures > 0
    }

    pub fn report(&self) -> String {
        let mut text = String::new();
        let mut line = |label: &str, value: String| {
            let _ = writeln!(text, "  {label:<16}{value}");
        };
        line("packets", self.packets());
        for format in &self.formats {
            let Format {
                width,
                height,
                profile,
                level,
                ..
            } = format;
            line(
                "format",
                format!("{width}x{height}, profile {profile}, level {level}"),
            );
        }
        line(
            "pictures",
            format!("{}, of them {} key pictures", self.pictures, self.keys),
        );
        if let (Some(first), Some(last)) = (self.first_picture, self.last_picture) {
            line("first picture", format!("after {} ms", first.as_millis()));
            line(
                "longest pause",
                format!("{} ms", self.longest_pause.as_millis()),
            );
            let shown = (last - first).as_secs_f64();
            if shown > 0.0 {
                let rate = f64::from(self.pictures - 1) / shown;
                let megabits = self.video_bytes as f64 * 8.0 / 1e6 / shown;
                line(
                    "average",
                    format!("{rate:.1} pictures/s, {megabits:.1} Mbit/s"),
                );
            }
        }
        line("lost packets", self.unpacker.lost.to_string());
        if self.unpacker.unknown > 0 {
            line(
                "not understood",
                format!("{} packets", self.unpacker.unknown),
            );
        }
        line(
            "key on request",
            match self.trial {
                Trial::NotYet => "not tried".into(),
                Trial::Asked(_) => "never came".into(),
                Trial::Answered(after) => format!("after {} ms", after.as_millis()),
            },
        );
        text
    }

    fn packets(&self) -> String {
        let kinds = self.payload_types.iter().map(|(kind, count)| match *kind {
            H264 => format!("{count} H.264"),
            HEVC => format!("{count} HEVC"),
            other => format!("{count} of type {other}"),
        });
        let kinds: Vec<String> = kinds.collect();
        if kinds.is_empty() {
            return "none".into();
        }
        kinds.join(", ")
    }
}

async fn send(wire: &impl Wire, port: u16, data: Vec<u8>) -> Result<()> {
    let sent = timeout(SEND, wire.send(port, data)).await;
    sent.context("the tunnel hangs")?
        .context("the tunnel closed")
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use idevice::core_device::rtcp::{PT_PSFB, PT_RECEIVER_REPORT};
    use tokio::sync::mpsc;
    use tokio::time::sleep;

    use super::super::h264::tests::parameter_sets;
    use super::*;

    const OURS: u32 = 0xAABB_CCDD;
    const PORT: u16 = 50_001;

    struct FakeWire {
        inbound: tokio::sync::Mutex<mpsc::UnboundedReceiver<Vec<u8>>>,
        sent: Mutex<Vec<(u16, Vec<u8>)>>,
        requests: mpsc::UnboundedSender<()>,
    }

    impl Wire for FakeWire {
        async fn receive(&self) -> io::Result<UdpDatagram> {
            let data = self.inbound.lock().await.recv().await;
            Ok(UdpDatagram {
                source_port: PORT,
                destination_port: 1,
                data: data.ok_or(io::ErrorKind::BrokenPipe)?,
            })
        }

        async fn send(&self, port: u16, data: Vec<u8>) -> io::Result<()> {
            if asks_for_key(&data) {
                let _ = self.requests.send(());
            }
            self.sent.lock().unwrap().push((port, data));
            Ok(())
        }
    }

    fn asks_for_key(data: &[u8]) -> bool {
        packet_types(data).contains(&PT_PSFB)
    }

    fn packet_types(mut data: &[u8]) -> Vec<u8> {
        let mut types = Vec::new();
        while let [_, kind, high, low, ..] = *data {
            types.push(kind);
            let words = usize::from(u16::from_be_bytes([high, low]));
            data = &data[(words + 1) * 4..];
        }
        types
    }

    struct FakePhone {
        out: mpsc::UnboundedSender<Vec<u8>>,
        sequence: u16,
        time: u32,
    }

    impl FakePhone {
        fn packet(&mut self, kind: u8, marker: bool, payload: &[u8]) {
            let mut bytes = vec![0x80, kind | u8::from(marker) << 7];
            bytes.extend(self.sequence.to_be_bytes());
            bytes.extend(self.time.to_be_bytes());
            bytes.extend([0, 0, 0, 7]);
            bytes.extend(payload);
            self.sequence += 1;
            let _ = self.out.send(bytes);
        }

        fn key(&mut self) {
            self.time += 1500;
            self.packet(H264, false, &parameter_sets(1328, 2896));
            self.packet(H264, true, &[0x65, 1]);
        }

        fn change(&mut self) {
            self.time += 1500;
            self.packet(H264, true, &[0x41, 1]);
        }

        /// What it says every second, also when the screen is still.
        fn sender_report(&self) {
            let mut bytes = vec![0x80, 200, 0, 6, 0, 0, 0, 7];
            bytes.extend([0; 20]);
            let _ = self.out.send(bytes);
        }
    }

    struct Outcome {
        result: Result<()>,
        recorder: Recorder,
        sent: Vec<(u16, Vec<u8>)>,
        video: Vec<u8>,
        packets: Vec<u8>,
    }

    /// Records from a phone that behaves as `phone` says, in simulated time.
    async fn record<F>(
        seconds: u64,
        phone: impl FnOnce(FakePhone, mpsc::UnboundedReceiver<()>) -> F,
    ) -> Outcome
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let (out, inbound) = mpsc::unbounded_channel();
        let (requests, asked) = mpsc::unbounded_channel();
        let wire = FakeWire {
            inbound: tokio::sync::Mutex::new(inbound),
            sent: Mutex::default(),
            requests,
        };
        let script = FakePhone {
            out,
            sequence: 65_000,
            time: 0,
        };
        tokio::spawn(phone(script, asked));
        let mut recorder = Recorder::new(OURS);
        let mut files = Files {
            video: Vec::new(),
            packets: Vec::new(),
        };
        let length = Duration::from_secs(seconds);
        let result = recorder.run(&wire, length, &mut files).await;
        Outcome {
            result,
            recorder,
            sent: wire.sent.into_inner().unwrap(),
            video: files.video,
            packets: files.packets,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn preview_recovers_after_overload_even_if_the_screen_stops_moving() {
        struct BusyOnce(Vec<Vec<u8>>, bool);
        impl Write for BusyOnce {
            fn write(&mut self, data: &[u8]) -> io::Result<usize> {
                if self.0.len() == 1 && !self.1 {
                    self.1 = true;
                    return Err(io::ErrorKind::WouldBlock.into());
                }
                self.0.push(data.to_vec());
                Ok(data.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let (out, inbound) = mpsc::unbounded_channel();
        let (requests, mut asked) = mpsc::unbounded_channel();
        let wire = FakeWire {
            inbound: tokio::sync::Mutex::new(inbound),
            sent: Mutex::default(),
            requests,
        };
        let mut phone = FakePhone {
            out,
            sequence: 0,
            time: 0,
        };
        phone.key();
        phone.change();
        phone.change();
        let mut files = Files {
            video: BusyOnce(Vec::new(), false),
            packets: io::sink(),
        };
        let mut recorder = Recorder::preview(OURS);
        let script = async {
            // Ignore the first request. The timer must retry without any new pictures.
            asked.recv().await.unwrap();
            asked.recv().await.unwrap();
            phone.key();
            phone.change();
            for _ in 0..30 {
                sleep(Duration::from_secs(1)).await;
                phone.sender_report();
            }
        };
        tokio::select! {
            () = script => panic!("preview did not finish"),
            result = recorder.run(&wire, Duration::from_secs(25), &mut files) => result.unwrap(),
        }
        let pictures = files.video.0;
        assert_eq!(pictures.len(), 3);
        assert_eq!(pictures[0], pictures[1]);
        assert_ne!(pictures[1], pictures[2]);
        assert_eq!(recorder.requests, 2);
        assert!(!recorder.resync);
    }

    #[tokio::test(start_paused = true)]
    async fn a_moving_screen_is_recorded() {
        let outcome = record(10, |mut phone, _asked| async move {
            sleep(Duration::from_millis(300)).await;
            phone.key();
            for _ in 0..30 {
                sleep(Duration::from_millis(20)).await;
                phone.change();
            }
            loop {
                sleep(Duration::from_secs(1)).await;
                phone.sender_report();
            }
        })
        .await;
        outcome.result.unwrap();
        assert!(outcome.recorder.worked());
        let report = outcome.recorder.report();
        assert!(report.contains("32 H.264"), "{report}");
        assert!(report.contains("1328x2896"), "{report}");
        assert!(report.contains("31, of them 1 key pictures"), "{report}");
        assert!(report.contains("after 300 ms"), "{report}");
        assert!(report.contains("50.0 pictures/s"), "{report}");
        assert!(report.contains("never came"), "{report}");
        assert!(outcome.video.starts_with(&[0, 0, 0, 1, 0x67]));
        // The first packet as it came, after its length.
        let length = parameter_sets(1328, 2896).len() as u32 + 12;
        assert_eq!(outcome.packets[..4], length.to_be_bytes());
        assert_eq!(outcome.packets[4..6], [0x80, H264]);
    }

    #[tokio::test(start_paused = true)]
    async fn the_phone_hears_from_us_every_second() {
        let outcome = record(10, |mut phone, _asked| async move {
            phone.key();
            loop {
                sleep(Duration::from_secs(1)).await;
                phone.sender_report();
            }
        })
        .await;
        outcome.result.unwrap();
        let reports: Vec<_> = outcome
            .sent
            .iter()
            .filter(|(_, data)| !asks_for_key(data))
            .collect();
        assert!((9..=11).contains(&reports.len()), "{}", reports.len());
        for (port, data) in reports {
            assert_eq!(*port, PORT);
            assert_eq!(packet_types(data)[0], PT_RECEIVER_REPORT);
            assert_eq!(data[4..8], OURS.to_be_bytes());
            assert_eq!(data[8..12], 7u32.to_be_bytes());
            assert_eq!(data[16..20], 65_001u32.to_be_bytes());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_key_picture_is_asked_for_once_and_timed() {
        let outcome = record(10, |mut phone, mut asked| async move {
            phone.key();
            loop {
                tokio::select! {
                    Some(()) = asked.recv() => {
                        sleep(Duration::from_millis(50)).await;
                        phone.key();
                    }
                    () = sleep(Duration::from_secs(1)) => phone.sender_report(),
                }
            }
        })
        .await;
        outcome.result.unwrap();
        let requests = outcome.sent.iter().filter(|(_, data)| asks_for_key(data));
        assert_eq!(requests.count(), 1);
        let report = outcome.recorder.report();
        assert!(report.contains("after 50 ms"), "{report}");
        assert!(report.contains("2, of them 2 key pictures"), "{report}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_loss_is_repaired_without_flooding_the_phone() {
        let outcome = record(4, |mut phone, _asked| async move {
            phone.key();
            phone.sequence += 3;
            loop {
                sleep(Duration::from_millis(20)).await;
                phone.change();
            }
        })
        .await;
        outcome.result.unwrap();
        assert_eq!(outcome.recorder.pictures, 1);
        assert_eq!(outcome.recorder.unpacker.lost, 3);
        let requests = outcome.sent.iter().filter(|(_, data)| asks_for_key(data));
        assert_eq!(requests.count(), 2);
    }

    #[tokio::test(start_paused = true)]
    async fn a_still_screen_is_no_failure_and_a_silent_phone_is_one() {
        let still = record(30, |mut phone, _asked| async move {
            phone.key();
            loop {
                sleep(Duration::from_secs(1)).await;
                phone.sender_report();
            }
        })
        .await;
        still.result.unwrap();

        let silent = record(30, |mut phone, _asked| async move {
            phone.key();
            sleep(Duration::from_secs(60)).await;
        })
        .await;
        assert_eq!(
            silent.result.unwrap_err().to_string(),
            "the phone has sent nothing for 10 seconds"
        );
        assert!(silent.recorder.worked());
    }

    #[tokio::test(start_paused = true)]
    async fn hevc_is_named_and_does_not_count_as_a_picture() {
        let outcome = record(5, |mut phone, _asked| async move {
            for _ in 0..4 {
                sleep(Duration::from_secs(1)).await;
                phone.packet(HEVC, true, &[0x26, 1, 1]);
            }
            sleep(Duration::from_secs(9)).await;
        })
        .await;
        outcome.result.unwrap();
        assert!(!outcome.recorder.worked());
        assert!(outcome.recorder.report().contains("4 HEVC"));
        assert!(outcome.video.is_empty());
        assert!(!outcome.packets.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn a_closed_tunnel_ends_the_recording() {
        let outcome = record(5, |mut phone, _asked| async move { phone.key() }).await;
        assert_eq!(outcome.result.unwrap_err().to_string(), "the tunnel closed");
    }
}
