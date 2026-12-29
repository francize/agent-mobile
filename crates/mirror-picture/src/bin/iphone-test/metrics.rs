//! Numeric-only measurements for one desktop worker. No frame, pointer,
//! identifier or error strings enter the sampler. Never write on the hot path.
use mirror_input::TouchPhase;
use std::{
    sync::{Mutex, OnceLock, mpsc},
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Distribution {
    count: u64,
    total: u64,
    max: u64,
    // Integer microseconds, upper bound per bin; last bin is unbounded.
    bins: [u64; 24],
}

impl Distribution {
    fn add(&mut self, elapsed: Duration) {
        let us = elapsed.as_micros() as u64;
        self.count += 1;
        self.total += us;
        self.max = self.max.max(us);
        let bin = us.max(1).next_power_of_two().ilog2() as usize;
        self.bins[bin.min(23)] += 1;
    }
    fn fields(&self) -> [u64; 4] {
        let mut n = (self.count * 95).div_ceil(100);
        let mut bound = self.max;
        for (i, k) in self.bins.iter().enumerate() {
            n = n.saturating_sub(*k);
            if n == 0 && i < 23 {
                bound = bound.min(1 << i);
                break;
            }
        }
        [self.count, self.total, bound, self.max]
    }
}

#[derive(Default)]
struct Sample {
    packets: u64,
    bytes: u64,
    full: u64,
    decoded: u64,
    decode: Distribution,
    paint: Distribution,
    gaps: Distribution,
    slow: u64,
    errors: u64,
    mouse: [u64; 3],
    hid: [u64; 3],
    failed: u64,
    write: Distribution,
}
#[derive(Default)]
struct Counters {
    sample: Sample,
    size: [u64; 4],
    first: [Option<u64>; 3],
    last: Option<Instant>,
    previous: u64,
}
struct Monitor {
    start: Instant,
    counters: Mutex<Counters>,
}
static ACTIVE: OnceLock<Monitor> = OnceLock::new();

fn update(f: impl FnOnce(&mut Counters, u64)) {
    if let Some(m) = ACTIVE.get()
        && let Ok(mut c) = m.counters.lock()
    {
        f(&mut c, m.start.elapsed().as_micros() as u64);
    }
}
pub fn packet(len: usize) {
    update(|c, t| {
        c.first[0].get_or_insert(t);
        c.sample.packets += 1;
        c.sample.bytes += len as u64;
    });
}
pub fn queue_full() {
    update(|c, _| c.sample.full += 1)
}
pub fn decode(elapsed: Duration, n: usize) {
    update(|c, t| {
        if n > 0 {
            c.first[1].get_or_insert(t);
        }
        c.sample.decoded += n as u64;
        c.sample.decode.add(elapsed);
    });
}
pub fn paint(w: i32, h: i32, dw: i32, dh: i32, elapsed: Duration, ok: bool) {
    update(|c, t| {
        if !ok {
            c.sample.errors += 1;
            return;
        }
        c.first[2].get_or_insert(t);
        c.size = [w as u64, h as u64, dw as u64, dh as u64];
        let now = Instant::now();
        if let Some(last) = c.last.replace(now) {
            let gap = now.duration_since(last);
            c.sample.gaps.add(gap);
            c.sample.slow += u64::from(gap > Duration::from_millis(50));
        }
        c.sample.paint.add(elapsed);
    });
}
fn index(phase: TouchPhase) -> usize {
    match phase {
        TouchPhase::Down => 0,
        TouchPhase::Move => 1,
        _ => 2,
    }
}
pub fn input(phase: TouchPhase) {
    update(|c, _| c.sample.mouse[index(phase)] += 1)
}
fn written(phase: TouchPhase, elapsed: Duration, ok: bool) {
    update(|c, _| {
        if ok {
            c.sample.hid[index(phase)] += 1
        } else {
            c.sample.failed += 1
        }
        c.sample.write.add(elapsed);
    });
}
fn emit() {
    let Some(m) = ACTIVE.get() else { return };
    let (now, period, size, first, s) = {
        let Ok(mut c) = m.counters.lock() else { return };
        let now = m.start.elapsed().as_micros() as u64;
        let period = now - c.previous;
        c.previous = now;
        (now, period, c.size, c.first, std::mem::take(&mut c.sample))
    };
    let mut fields = vec![now, period];
    fields.extend(size);
    fields.extend(first.map(Option::unwrap_or_default));
    fields.extend([s.packets, s.bytes, s.full, s.decoded]);
    fields.extend(s.decode.fields());
    fields.extend(s.paint.fields());
    fields.extend(s.gaps.fields());
    fields.extend([s.slow, s.errors]);
    fields.extend(s.mouse);
    fields.extend(s.hid);
    fields.push(s.failed);
    fields.extend(s.write.fields());
    let row = fields
        .iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(",");
    println!("@sample|{row}");
}

pub struct Sampler(Option<mpsc::Sender<()>>, Option<thread::JoinHandle<()>>);
impl Drop for Sampler {
    fn drop(&mut self) {
        drop(self.0.take());
        if let Some(h) = self.1.take() {
            let _ = h.join();
        }
    }
}

pub fn start() -> Sampler {
    println!("@sampler_start");
    let _ = ACTIVE.set(Monitor {
        start: Instant::now(),
        counters: Mutex::default(),
    });
    mirror_input::observe_hid_writes(written);
    let (tx, rx) = mpsc::channel::<()>();
    let handle = thread::Builder::new().spawn(move || {
        while matches!(
            rx.recv_timeout(Duration::from_secs(1)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            emit();
        }
        emit();
    });
    if handle.is_err() {
        println!("@sampler_failed");
    }
    Sampler(Some(tx), handle.ok())
}

#[test]
fn bounds_and_tail() {
    let mut hist = Distribution::default();
    assert_eq!(hist.fields(), [0; 4]);
    for _ in 0..19 {
        hist.add(Duration::from_micros(300));
    }
    hist.add(Duration::from_micros(50000));
    assert_eq!(hist.fields(), [20, 55700, 512, 50000]);
}
