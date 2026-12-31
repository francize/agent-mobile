//! Fakes shared by the tests. No device, no microphone, no service.
use crate::{Phase, PhoneButton, PhoneError, PhoneInput, VideoFrame, peer::Wire};
use async_trait::async_trait;
use bytes::Bytes;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    Touch(Phase, f64, f64),
    Button(PhoneButton),
    Key(u16),
    Text(String),
    Back,
}

pub enum Fault {
    Error(PhoneError),
    /// The write never returns.
    Hang,
}

/// Records every call, including the ones it was told to fail.
#[derive(Clone, Default)]
pub struct FakePhone {
    log: Arc<Mutex<Vec<(Instant, Input)>>>,
    faults: Arc<Mutex<HashMap<usize, Fault>>>,
    has_back: bool,
    pub input_wait: Duration,
}

impl FakePhone {
    /// Like an Android phone.
    pub fn with_back() -> Self {
        Self {
            has_back: true,
            ..Self::default()
        }
    }

    /// The call with this index, from 0, fails.
    pub fn failing(index: usize, fault: Fault) -> Self {
        let phone = Self::default();
        phone.faults.lock().unwrap().insert(index, fault);
        phone
    }

    pub fn inputs(&self) -> Vec<Input> {
        self.timed().into_iter().map(|(_, input)| input).collect()
    }

    pub fn timed(&self) -> Vec<(Instant, Input)> {
        self.log.lock().unwrap().clone()
    }

    pub fn phases(&self) -> Vec<Phase> {
        let phase = |input| match input {
            Input::Touch(phase, ..) => Some(phase),
            _ => None,
        };
        self.inputs().into_iter().filter_map(phase).collect()
    }

    async fn call(&self, input: Input) -> Result<(), PhoneError> {
        let index = {
            let mut log = self.log.lock().unwrap();
            log.push((Instant::now(), input));
            log.len() - 1
        };
        let fault = self.faults.lock().unwrap().remove(&index);
        match fault {
            None => Ok(()),
            Some(Fault::Error(error)) => Err(error),
            Some(Fault::Hang) => std::future::pending().await,
        }
    }
}

#[async_trait]
impl PhoneInput for FakePhone {
    fn input_wait(&self) -> Duration {
        self.input_wait
    }
    async fn touch(&mut self, phase: Phase, x: f64, y: f64) -> Result<(), PhoneError> {
        self.call(Input::Touch(phase, x, y)).await
    }
    async fn button(&mut self, button: PhoneButton) -> Result<(), PhoneError> {
        self.call(Input::Button(button)).await
    }
    async fn key(&mut self, usage: u16) -> Result<(), PhoneError> {
        self.call(Input::Key(usage)).await
    }
    async fn text(&mut self, text: &str) -> Result<(), PhoneError> {
        self.call(Input::Text(text.into())).await
    }
    async fn back(&mut self) -> Result<bool, PhoneError> {
        if self.has_back {
            self.call(Input::Back).await?;
        }
        Ok(self.has_back)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Medium {
    Text,
    Video,
    Audio,
}

/// The transport in memory.
#[derive(Default)]
pub struct FakeWire {
    pub texts: Mutex<Vec<String>>,
    pub video: Mutex<Vec<(Bytes, Duration)>>,
    pub audio: Mutex<Vec<(Instant, Bytes)>>,
    pub closed: Mutex<usize>,
    /// Writes of this kind never return.
    pub stalled: Mutex<Option<Medium>>,
}

impl FakeWire {
    async fn pass(&self, medium: Medium) {
        let stalled = *self.stalled.lock().unwrap() == Some(medium);
        if stalled {
            std::future::pending::<()>().await;
        }
    }
}

#[async_trait]
impl Wire for FakeWire {
    async fn text(&self, text: String) -> anyhow::Result<()> {
        self.pass(Medium::Text).await;
        self.texts.lock().unwrap().push(text);
        Ok(())
    }
    async fn video(&self, data: Bytes, duration: Duration) -> anyhow::Result<()> {
        self.pass(Medium::Video).await;
        self.video.lock().unwrap().push((data, duration));
        Ok(())
    }
    async fn audio(&self, data: Bytes, _: Duration) -> anyhow::Result<()> {
        self.pass(Medium::Audio).await;
        self.audio.lock().unwrap().push((Instant::now(), data));
        Ok(())
    }
    async fn close(&self) {
        *self.closed.lock().unwrap() += 1;
    }
}

/// An access unit that is right in everything but its picture. `tag` tells frames apart.
pub fn frame(ts_ms: u64, key: bool, tag: u8) -> VideoFrame {
    let nal = |header: u8, body: &[u8]| [&[0, 0, 0, 1, header], body].concat();
    let data = if key {
        let sps = nal(0x67, &[0x42, 0xE0, 0x1F, 0xDA, 0x01, 0xE0, 0x08, 0x97]);
        let pps = nal(0x68, &[0xCE, 0x3C, 0x80]);
        [sps, pps, nal(0x65, &[0x88, tag, 0x5A, 0x5A])].concat()
    } else {
        nal(0x41, &[0x9A, tag, 0x5A, 0x5A])
    };
    VideoFrame {
        ts_ns: ts_ms * 1_000_000,
        key,
        data: data.into(),
    }
}

/// Answers every request on `listener` alike. An empty status hangs up instead.
/// Returns the first line, the body and the headers of each request.
pub fn serve_http(
    listener: TcpListener,
    status: &'static str,
    body: String,
) -> Arc<Mutex<Vec<(String, String, String)>>> {
    let requests = Arc::new(Mutex::new(Vec::new()));
    let log = requests.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let request = read_request(&mut stream).await;
            log.lock().unwrap().push(request);
            let length = body.len();
            let reply = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
            );
            if !status.is_empty() {
                let _ = stream.write_all(reply.as_bytes()).await;
            }
        }
    });
    requests
}

async fn read_request(stream: &mut tokio::net::TcpStream) -> (String, String, String) {
    let mut raw = Vec::new();
    loop {
        let text = String::from_utf8_lossy(&raw).into_owned();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length = head
                .lines()
                .filter_map(|line| line.split_once(": "))
                .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                .and_then(|(_, length)| length.parse().ok())
                .unwrap_or(0);
            if body.len() >= length {
                let (line, headers) = head.split_once("\r\n").unwrap_or((head, ""));
                return (line.into(), body.into(), headers.into());
            }
        }
        if stream.read_buf(&mut raw).await.unwrap_or(0) == 0 {
            return Default::default();
        }
    }
}
