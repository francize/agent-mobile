//! A scripted stand-in for the service: a real WebRTC peer inside this process, for the demo and
//! for tests. It counts packets but never looks at pixels, and needs no network or credentials.
use crate::{
    ErrorCode,
    audio::OpenMic,
    peer::{Failure, Link, Offer},
    rtc,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    f64::consts::TAU,
    sync::{
        Arc, Weak,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::{
    sync::mpsc,
    task::JoinHandle,
    time::{Duration, interval, sleep, timeout},
};
use webrtc::{
    api::APIBuilder,
    data_channel::{RTCDataChannel, data_channel_state::RTCDataChannelState},
    peer_connection::{
        RTCPeerConnection, peer_connection_state::RTCPeerConnectionState as State,
        sdp::session_description::RTCSessionDescription,
    },
    rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication,
    rtp_transceiver::rtp_codec::RTPCodecType,
    track::track_remote::TrackRemote,
};

const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);
const REPLY_TIMEOUT: Duration = Duration::from_secs(10);
/// Pause before each command, about as long as the real service takes.
const THINKING: Duration = Duration::from_millis(400);
const MIN_AUDIO_PACKETS: usize = 3;

/// What arrived at the far end.
#[derive(Default)]
pub(crate) struct Received {
    pub video_frames: AtomicUsize,
    pub audio_packets: AtomicUsize,
    /// RTP time of every frame.
    #[cfg(test)]
    pub video_times: std::sync::Mutex<Vec<u32>>,
}

pub(crate) async fn connect(received: Arc<Received>) -> Result<Link, Failure> {
    let offer = Offer::create().await?;
    let answer = timeout(ANSWER_TIMEOUT, answer(offer.sdp.clone(), received))
        .await
        .context("the demo peer timed out")
        .flatten()
        .map_err(|e| Failure::new(ErrorCode::Service, format!("{e:#}")))?;
    offer.accept(&answer).await
}

/// Starts the far end. It lives as long as the connection.
async fn answer(offer: String, received: Arc<Received>) -> Result<String> {
    let api = APIBuilder::new()
        .with_media_engine(rtc::media_engine()?)
        .build();
    let pc = Arc::new(api.new_peer_connection(Default::default()).await?);

    let (gone, mut ended) = mpsc::channel(1);
    pc.on_peer_connection_state_change(Box::new(move |state| {
        if matches!(state, State::Failed | State::Disconnected | State::Closed) {
            let _ = gone.try_send(());
        }
        Box::pin(async {})
    }));
    let (opened, channels) = mpsc::channel(1);
    pc.on_data_channel(Box::new(move |channel| {
        let _ = opened.try_send(channel);
        Box::pin(async {})
    }));
    let (far_end, counters) = (Arc::downgrade(&pc), received.clone());
    pc.on_track(Box::new(move |track, _, _| {
        tokio::spawn(count(track, far_end.clone(), counters.clone()));
        Box::pin(async {})
    }));

    pc.set_remote_description(RTCSessionDescription::offer(offer)?)
        .await?;
    let mut gathered = pc.gathering_complete_promise().await;
    pc.set_local_description(pc.create_answer(None).await?)
        .await?;
    gathered.recv().await;
    let local = pc.local_description().await.context("missing answer")?;

    tokio::spawn(async move {
        tokio::select! {
            _ = ended.recv() => {}
            result = converse(channels, &received) => {
                tracing::warn!("the demo peer stopped: {result:?}");
            }
        }
        let _ = pc.close().await;
    });
    Ok(local.sdp)
}

async fn count(track: Arc<TrackRemote>, pc: Weak<RTCPeerConnection>, received: Arc<Received>) {
    let video = track.kind() == RTPCodecType::Video;
    if video && let Some(pc) = pc.upgrade() {
        // Like any decoder that joins late.
        let request = PictureLossIndication {
            sender_ssrc: 0,
            media_ssrc: track.ssrc(),
        };
        let _ = pc.write_rtcp(&[Box::new(request)]).await;
    }
    while let Ok((packet, _)) = track.read_rtp().await {
        if !video {
            received.audio_packets.fetch_add(1, Ordering::Relaxed);
        } else if packet.header.marker {
            #[cfg(test)]
            received
                .video_times
                .lock()
                .unwrap()
                .push(packet.header.timestamp);
            received.video_frames.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Answers every typed instruction with the same short script.
async fn converse(
    mut channels: mpsc::Receiver<Arc<RTCDataChannel>>,
    received: &Received,
) -> Result<()> {
    let channel = channels.recv().await.context("no data channel")?;
    let (prompt, mut prompts) = mpsc::unbounded_channel();
    let (result, mut results) = mpsc::unbounded_channel();
    channel.on_message(Box::new(move |message| {
        let message: Value = serde_json::from_slice(&message.data).unwrap_or_default();
        let _ = match message["type"].as_str() {
            Some("input.text.append") => prompt.send(message),
            Some("computer.command.results") => result.send(message),
            _ => Ok(()),
        };
        Box::pin(async {})
    }));
    while channel.ready_state() != RTCDataChannelState::Open
        || received.audio_packets.load(Ordering::Relaxed) < MIN_AUDIO_PACKETS
    {
        sleep(Duration::from_millis(20)).await;
    }
    send(&channel, json!({"type": "session.created"})).await?;
    let mut turn = 0;
    while prompts.recv().await.is_some() {
        send(&channel, json!({"type": "input.accepted"})).await?;
        play(&channel, &mut results, turn).await?;
        turn += 1;
    }
    Ok(())
}

/// Coordinates suit any phone frame, upright or on its side.
fn script() -> [Value; 5] {
    [
        json!({"type": "computer.move", "x": 240, "y": 420}),
        json!({"type": "computer.scroll", "dx": 0, "dy": 300}),
        json!({"type": "computer.sleep", "ms": 600}),
        json!({"type": "computer.click", "x": 240, "y": 300}),
        json!({"type": "computer.stop"}),
    ]
}

/// One command at a time, each after the result of the one before. A failed one ends the turn.
async fn play(
    channel: &RTCDataChannel,
    results: &mut mpsc::UnboundedReceiver<Value>,
    turn: usize,
) -> Result<()> {
    for (step, command) in script().into_iter().enumerate() {
        sleep(THINKING).await;
        let id = format!("demo-{turn}-{step}");
        let update = json!({"command_id": id, "op": "ready", "command": command});
        let batch = json!({"type": "computer.commands", "batch_seq": step, "updates": [update]});
        send(channel, batch).await?;
        let reply = timeout(REPLY_TIMEOUT, results.recv())
            .await
            .context("no result in time")?
            .context("connection closed")?;
        let result = &reply["results"][0];
        ensure!(result["command_id"] == id, "a result for another command");
        if result["status"] != "succeeded" {
            let code = result["code"].as_str().unwrap_or_default();
            ensure!(!code.is_empty(), "a failed result without a code");
            return Ok(());
        }
    }
    Ok(())
}

async fn send(channel: &RTCDataChannel, message: Value) -> Result<()> {
    channel.send_text(message.to_string()).await?;
    Ok(())
}

struct StopOnDrop(JoinHandle<()>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// A made-up voice, so the demo shows a level without asking for the real microphone.
pub(crate) fn microphone() -> OpenMic {
    Arc::new(|frames| {
        let voice = tokio::spawn(async move {
            let mut tick = interval(Duration::from_millis(20));
            for n in 0_usize.. {
                tick.tick().await;
                if frames.send(voice(n)).is_err() {
                    return;
                }
            }
        });
        Ok(Box::new(StopOnDrop(voice)))
    })
}

/// Frame `n` of a 220 Hz hum that swells about twice a second.
fn voice(n: usize) -> Vec<i16> {
    let sample = |i: usize| {
        let t = (n * 960 + i) as f64 / 48_000.0;
        let swell = (TAU * t).sin().powi(2);
        (t * 220.0 * TAU).sin() * swell * 8000.0
    };
    (0..960).map(|i| sample(i) as i16).collect()
}
