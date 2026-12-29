use super::*;
use std::collections::VecDeque;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    time::timeout,
};

fn segment(src: u16, dst: u16, seq: u32, ack: u32, flags: u8, data: &[u8]) -> Vec<u8> {
    let mut t = Vec::new();
    t.extend(src.to_be_bytes());
    t.extend(dst.to_be_bytes());
    t.extend(seq.to_be_bytes());
    t.extend(ack.to_be_bytes());
    t.extend([0x50, flags, 2, 0, 0, 0, 0, 0]);
    t.extend(data);
    t
}

// A separate peer, deliberately not using the codec under test.
struct Peer {
    version: u32,
    data: VecDeque<Vec<u8>>,
    writes: Vec<usize>,
    setup: bool,
    resets: Vec<u16>,
    next: u16,
}

impl Peer {
    fn new(version: u32) -> Self {
        Self {
            version,
            data: VecDeque::new(),
            writes: vec![],
            setup: false,
            resets: Vec::new(),
            next: 0,
        }
    }
}

impl Bulk for Peer {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        if let Some(data) = self.data.pop_front() {
            buf[..data.len()].copy_from_slice(&data);
            return Ok(data.len());
        }
        std::thread::sleep(Duration::from_millis(1));
        Ok(0)
    }
    fn write(&mut self, buf: &[u8]) -> Result<()> {
        self.writes.push(buf.len());
        if buf.is_empty() {
            return Ok(());
        }
        assert_eq!(word(buf, 4) as usize, buf.len());
        if word(buf, 0) == 0 {
            assert_eq!(
                buf,
                &[0, 0, 0, 0, 0, 0, 0, 20, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0]
            );
            let mut version = buf.to_vec();
            version[11] = self.version as u8;
            self.data.extend(version.chunks(7).map(<[u8]>::to_vec));
            return Ok(());
        }
        let h = if self.version == 2 {
            assert_eq!(&buf[8..12], &[0xfe, 0xed, 0xfa, 0xce]);
            assert_eq!(short(buf, 12), self.next);
            self.next += 1;
            if word(buf, 0) == 2 {
                assert!(!self.setup);
                assert_eq!(&buf[12..], &[0, 0, 255, 255, 7]);
                self.setup = true;
                return Ok(());
            }
            assert!(self.setup);
            16
        } else {
            8
        };
        assert_eq!(word(buf, 0), 6);
        let t = &buf[h..];
        let seq = word(t, 4);
        let data = &t[20..];
        let (flags, ack) = match t[13] {
            SYN => {
                assert_eq!(seq, 0);
                (SYN | ACK, 1)
            }
            ACK if !data.is_empty() => {
                assert!((101..=100 + seq).contains(&word(t, 8)));
                (ACK, seq + data.len() as u32)
            }
            RST => {
                self.resets.push(short(t, 0));
                return Ok(());
            }
            ACK => return Ok(()),
            _ => panic!("Unexpected TCP flags"),
        };
        let tcp = segment(short(t, 2), short(t, 0), 100 + seq, ack, flags, data);
        let mut reply = 6u32.to_be_bytes().to_vec();
        reply.extend(((h + tcp.len()) as u32).to_be_bytes());
        if h == 16 {
            reply.extend([0xfa, 0xce, 0xfa, 0xce, 0, 1, 0, 2])
        }
        reply.extend(tcp);
        self.data.extend(reply.chunks(8191).map(<[u8]>::to_vec));
        Ok(())
    }
}

#[tokio::test]
async fn two_ports_round_trip_over_fragmented_usb() {
    for version in [1, 2] {
        let (tx, rx) = mpsc::channel(8);
        let task = tokio::task::spawn_blocking(move || {
            let mut peer = Peer::new(version);
            run(&mut { rx }, &mut peer, 512, || false).unwrap();
            peer
        });
        timeout(Duration::from_secs(5), async move {
            let connect = |port| {
                let (reply, rx) = oneshot::channel();
                tx.try_send(Connect { port, reply }).unwrap();
                rx
            };
            let (a, b) = tokio::join!(connect(62078), connect(12345));
            let (mut a, mut b) = (a.unwrap(), b.unwrap());
            let payload = vec![17; 65537];
            a.write_all(&payload).await.unwrap();
            b.write_all(b"second").await.unwrap();
            let mut short = [0; 6];
            b.read_exact(&mut short).await.unwrap();
            assert_eq!(&short, b"second");
            let mut echo = vec![0; payload.len()];
            a.read_exact(&mut echo).await.unwrap();
            assert_eq!(echo, payload);
            drop(tx);
        })
        .await
        .unwrap();
        let peer = task.await.unwrap();
        assert_eq!(peer.setup, version == 2);
        let mut resets = peer.resets;
        resets.sort_unstable();
        assert_eq!(resets, [1, 2]);
    }
}

#[test]
fn coalesced_and_invalid_frames() {
    let mut codec = Framing {
        version: 2,
        ..Default::default()
    };
    let mut data = BytesMut::from(
        &[
            0, 0, 0, 1, 0, 0, 0, 17, 0xfa, 0xce, 0xfa, 0xce, 0, 4, 0, 5, 7,
        ][..],
    );
    let good = data.clone();
    data.extend_from_slice(&good);
    for _ in 0..2 {
        let (kind, body) = codec.decode(&mut data).unwrap().unwrap();
        assert_eq!((kind, body.as_ref(), codec.received), (1, &[7u8][..], 5));
    }
    assert!(data.is_empty());
    for len in [0u32, 15, 1048577] {
        let mut bad = good.clone();
        bad[4..8].copy_from_slice(&len.to_be_bytes());
        assert!(codec.decode(&mut bad).is_err());
    }
    let mut bad = good;
    bad[8] = 0;
    assert!(codec.decode(&mut bad).is_err());
}

#[test]
fn bulk_boundary_uses_one_extra_empty_transfer() {
    #[derive(Default)]
    struct Count(Vec<usize>);
    impl Bulk for Count {
        fn read(&mut self, _: &mut [u8]) -> Result<usize> {
            unreachable!()
        }
        fn write(&mut self, b: &[u8]) -> Result<()> {
            self.0.push(b.len());
            Ok(())
        }
    }
    let mut b = Count::default();
    transfer(&mut b, 512, vec![0; 512]).unwrap();
    transfer(&mut b, 512, vec![0; 513]).unwrap();
    assert_eq!(b.0, [512, 0, 513]);
}

#[tokio::test]
async fn credit_duplicates_gaps_and_orderly_close() {
    let (reply, rx) = oneshot::channel();
    let mut ch = Channel::new(1, Connect { port: 2, reply });
    ch.packet(SYN, &[]);
    let mut out = vec![];
    let mut syn = segment(2, 1, 0, 1, SYN | ACK, &[]);
    syn[14] = 0;
    assert!(ch.receive(&syn, &mut out).unwrap());
    let mut app = rx.await.unwrap();
    app.write_all(b"test").await.unwrap();
    out.clear();
    assert!(ch.pump(&mut out));
    assert!(out.is_empty());
    assert!(
        ch.receive(&segment(2, 1, 1, 1, ACK, &[]), &mut out)
            .unwrap()
    );
    assert!(ch.pump(&mut out));
    assert_eq!(&out[0][20..], b"test");
    for (seq, bytes, flags) in [
        (1, b"abc", ACK),
        (1, b"abc", ACK),
        (6, b"gap", ACK),
        (3, b"cde", ACK | FIN),
    ] {
        assert!(
            ch.receive(&segment(2, 1, seq, 5, flags, bytes), &mut out)
                .unwrap()
        );
    }
    assert_eq!(ch.received, 7);
    assert!(!ch.pump(&mut out));
    drop(ch);
    let mut buf = vec![];
    timeout(Duration::from_secs(1), app.read_to_end(&mut buf))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(buf, b"abcde");
}

#[test]
fn cancellation_reset_and_invalid_ack() {
    let (reply, rx) = oneshot::channel();
    let mut ch = Channel::new(1, Connect { port: 2, reply });
    ch.packet(SYN, &[]);
    let mut out = vec![];
    assert!(
        ch.receive(&segment(2, 1, 0, 2, SYN | ACK, &[]), &mut out)
            .is_err()
    );
    assert!(
        !ch.receive(&segment(2, 1, 0, 1, RST, &[]), &mut out)
            .unwrap()
    );
    drop(rx);
    assert!(!ch.pump(&mut out));
    assert_eq!(out[0][13], RST);
}

#[test]
fn wrong_phone_or_packet_size_stops_before_any_io() {
    for (serial, size) in [("test-phone-b", 512), ("test-phone-a", 0)] {
        let (_tx, rx) = mpsc::channel(8);
        let mut runner = super::super::Runner {
            id: "test-phone-a".into(),
            rx,
            started: false,
        };
        let mut peer = Peer::new(2);
        assert!(runner.run(serial, &mut peer, size, || true).is_err());
        assert!(peer.writes.is_empty());
    }
}

#[test]
fn stop_during_handshake_closes_pending_requests() {
    let (tx, rx) = mpsc::channel(8);
    let (reply, mut result) = oneshot::channel();
    tx.try_send(Connect { port: 62078, reply }).unwrap();
    let mut peer = Peer::new(2);
    let reads = std::cell::Cell::new(0);
    run(&mut { rx }, &mut peer, 512, || {
        reads.set(reads.get() + 1);
        reads.get() > 2
    })
    .unwrap();
    assert_eq!(peer.writes, [20]);
    assert!(tx.is_closed());
    assert!(matches!(
        result.try_recv(),
        Err(oneshot::error::TryRecvError::Closed)
    ));
}

#[test]
fn no_version_when_already_stopping() {
    let (_tx, rx) = mpsc::channel(8);
    let mut peer = Peer::new(2);
    run(&mut { rx }, &mut peer, 512, || true).unwrap();
    assert!(peer.writes.is_empty());
}

#[test]
fn same_configuration_never_repeats_version() {
    let (_tx, rx) = mpsc::channel(8);
    let mut runner = super::super::Runner {
        id: "fixture".into(),
        rx,
        started: false,
    };
    let mut peer = Peer::new(2);
    let calls = std::cell::Cell::new(0);
    runner
        .run("fixture", &mut peer, 512, || {
            calls.set(calls.get() + 1);
            calls.get() > 2
        })
        .unwrap();
    assert!(runner.run("fixture", &mut peer, 512, || false).is_err());
    assert_eq!(peer.writes, [20]);
}
