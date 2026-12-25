//! Our WebRTC peer: one Opus track, one H.264 track and the channel for messages.
use anyhow::{Context, Result, ensure};
use std::{net::IpAddr, sync::Arc, time::Duration};
use tokio::time::timeout;
use webrtc::{
    api::{
        APIBuilder,
        interceptor_registry::register_default_interceptors,
        media_engine::{MIME_TYPE_H264, MIME_TYPE_OPUS, MediaEngine},
        setting_engine::SettingEngine,
    },
    data_channel::RTCDataChannel,
    interceptor::registry::Registry,
    peer_connection::{RTCPeerConnection, sdp::session_description::RTCSessionDescription},
    rtcp::payload_feedbacks::{
        full_intra_request::FullIntraRequest, picture_loss_indication::PictureLossIndication,
    },
    rtp_transceiver::{
        RTCPFeedback,
        rtp_codec::{
            RTCRtpCodecCapability, RTCRtpCodecParameters, RTCRtpHeaderExtensionCapability,
            RTPCodecType,
        },
    },
    sdp::extmap::SDES_MID_URI,
    track::track_local::{TrackLocal, track_local_static_sample::TrackLocalStaticSample},
};

const CHANNEL: &str = "skydive_v1";
const GATHERING_TIMEOUT: Duration = Duration::from_secs(5);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(3);
/// Together 12 s until a service that cannot be reached is given up. The library waits for 30.
const ICE_DISCONNECTED: Duration = Duration::from_secs(5);
const ICE_FAILED: Duration = Duration::from_secs(7);
const ICE_KEEPALIVE: Duration = Duration::from_secs(2);

/// RFC 7587 demands two channels here, also for a voice in mono.
fn opus() -> RTCRtpCodecCapability {
    RTCRtpCodecCapability {
        mime_type: MIME_TYPE_OPUS.into(),
        clock_rate: 48_000,
        channels: 2,
        sdp_fmtp_line: "minptime=10;useinbandfec=1".into(),
        rtcp_feedback: Vec::new(),
    }
}

/// Constrained baseline, the only kind that the service takes and that our encoders make.
fn h264() -> RTCRtpCodecCapability {
    let feedback = |typ: &str, parameter: &str| RTCPFeedback {
        typ: typ.into(),
        parameter: parameter.into(),
    };
    RTCRtpCodecCapability {
        mime_type: MIME_TYPE_H264.into(),
        clock_rate: 90_000,
        channels: 0,
        sdp_fmtp_line: "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f"
            .into(),
        rtcp_feedback: vec![
            feedback("goog-remb", ""),
            feedback("ccm", "fir"),
            feedback("nack", ""),
            feedback("nack", "pli"),
        ],
    }
}

/// Only what we send, so that an answer cannot pick anything else.
pub(crate) fn media_engine() -> Result<MediaEngine> {
    let mut engine = MediaEngine::default();
    for (kind, payload_type, capability) in [
        (RTPCodecType::Audio, 111, opus()),
        (RTPCodecType::Video, 125, h264()),
    ] {
        let codec = RTCRtpCodecParameters {
            capability,
            payload_type,
            ..Default::default()
        };
        engine.register_codec(codec, kind)?;
        let uri = SDES_MID_URI.into();
        engine.register_header_extension(RTCRtpHeaderExtensionCapability { uri }, kind, None)?;
    }
    Ok(engine)
}

fn settings() -> SettingEngine {
    let mut settings = SettingEngine::default();
    settings.set_ice_timeouts(
        Some(ICE_DISCONNECTED),
        Some(ICE_FAILED),
        Some(ICE_KEEPALIVE),
    );
    // A link-local address means nothing without its interface.
    settings.set_ip_filter(Box::new(|address| match address {
        IpAddr::V4(_) => true,
        IpAddr::V6(address) => !address.is_unicast_link_local(),
    }));
    settings
}

pub(crate) struct RtcPeer {
    pub pc: Arc<RTCPeerConnection>,
    pub audio: Arc<TrackLocalStaticSample>,
    pub video: Arc<TrackLocalStaticSample>,
    pub channel: Arc<RTCDataChannel>,
}

impl RtcPeer {
    async fn new() -> Result<Self> {
        let mut engine = media_engine()?;
        let interceptors = register_default_interceptors(Registry::new(), &mut engine)?;
        let api = APIBuilder::new()
            .with_media_engine(engine)
            .with_interceptor_registry(interceptors)
            .with_setting_engine(settings())
            .build();
        // No STUN or TURN: the service has a public address, and our packets open the way back.
        let pc = Arc::new(api.new_peer_connection(Default::default()).await?);
        let track = |codec, id: &str| {
            Arc::new(TrackLocalStaticSample::new(
                codec,
                id.into(),
                "stream0".into(),
            ))
        };
        // Their order is that of the SDP, and only this one is known to work.
        let (audio, video) = (track(opus(), "audio0"), track(h264(), "video0"));
        pc.add_track(audio.clone() as Arc<dyn TrackLocal + Send + Sync>)
            .await?;
        pc.add_track(video.clone() as Arc<dyn TrackLocal + Send + Sync>)
            .await?;
        let channel = pc.create_data_channel(CHANNEL, None).await?;
        // The service may speak. Nobody listens, but the packets must not pile up.
        pc.on_track(Box::new(|track, _, _| {
            tokio::spawn(async move { while track.read_rtp().await.is_ok() {} });
            Box::pin(async {})
        }));
        Ok(Self {
            pc,
            audio,
            video,
            channel,
        })
    }

    /// A peer and its offer, complete with all addresses: there is no way to send more later.
    pub async fn offer() -> Result<(Self, String)> {
        let peer = Self::new().await?;
        let mut gathered = peer.pc.gathering_complete_promise().await;
        let offer = peer.pc.create_offer(None).await?;
        peer.pc.set_local_description(offer).await?;
        if timeout(GATHERING_TIMEOUT, gathered.recv()).await.is_err() {
            tracing::warn!("still looking for local addresses, going on with those found");
        }
        let local = peer.pc.local_description().await;
        let sdp = local.context("no local description")?.sdp;
        Ok((peer, sdp))
    }

    /// Takes the answer. The connection comes up later.
    pub async fn accept(&self, answer: &str) -> Result<()> {
        let answer = RTCSessionDescription::answer(answer.into())?;
        ensure!(takes_h264(&answer)?, "the service does not take our video");
        Ok(self.pc.set_remote_description(answer).await?)
    }

    /// Calls `wanted` when the far end cannot decode. It must return at once.
    ///
    /// Reads the feedback of all tracks for as long as the connection lives. The library sends
    /// lost packets again only when somebody does.
    pub async fn on_keyframe_request(&self, wanted: impl Fn() + Clone + Send + 'static) {
        for sender in self.pc.get_senders().await {
            let wanted = wanted.clone();
            tokio::spawn(async move {
                while let Ok((packets, _)) = sender.read_rtcp().await {
                    let asks = packets.iter().any(|packet| {
                        let packet = packet.as_any();
                        packet.is::<PictureLossIndication>() || packet.is::<FullIntraRequest>()
                    });
                    if asks {
                        wanted();
                    }
                }
            });
        }
    }

    pub async fn close(&self) {
        close(&self.pc).await;
    }
}

async fn close(pc: &RTCPeerConnection) {
    if timeout(CLOSE_TIMEOUT, pc.close()).await.is_err() {
        tracing::warn!("WebRTC close timed out");
    }
}

/// Covers a connection attempt dropped half way. Closing twice is a no-op.
impl Drop for RtcPeer {
    fn drop(&mut self) {
        let pc = self.pc.clone();
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move { close(&pc).await });
        }
    }
}

/// Port 0 is a refusal. Without this check a session would run, but blind.
fn takes_h264(answer: &RTCSessionDescription) -> Result<bool> {
    let sdp = answer.unmarshal()?;
    let is_h264 = |map: &str| map.to_ascii_uppercase().contains("H264/90000");
    Ok(sdp.media_descriptions.iter().any(|media| {
        let mut maps = media.attributes.iter().filter(|a| a.key == "rtpmap");
        media.media_name.media == "video"
            && media.media_name.port.value != 0
            && maps.any(|map| map.value.as_deref().is_some_and(is_h264))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parts of the offer that the service is known to accept.
    #[tokio::test]
    async fn the_offer_holds_one_codec_each_and_all_addresses() {
        let (peer, sdp) = RtcPeer::offer().await.unwrap();
        let sections: Vec<&str> = sdp.split("\r\nm=").skip(1).collect();
        let [audio, video, messages] = sections[..] else {
            panic!("{sdp}");
        };
        assert!(audio.starts_with("audio 9 UDP/TLS/RTP/SAVPF 111\r\n"));
        assert!(audio.contains("a=rtpmap:111 opus/48000/2\r\n"));
        assert!(audio.contains("a=fmtp:111 minptime=10;useinbandfec=1\r\n"));
        assert!(video.starts_with("video 9 UDP/TLS/RTP/SAVPF 125\r\n"));
        assert!(video.contains("a=rtpmap:125 H264/90000\r\n"));
        assert!(video.contains(
            "a=fmtp:125 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f\r\n"
        ));
        for feedback in ["goog-remb", "ccm fir", "nack", "nack pli", "transport-cc"] {
            let line = format!("a=rtcp-fb:125 {feedback}");
            assert!(video.lines().any(|l| l.trim_end() == line), "{line}");
        }
        for media in [audio, video] {
            assert!(media.contains("urn:ietf:params:rtp-hdrext:sdes:mid"));
            assert!(media.contains("a=sendrecv"));
        }
        assert!(messages.starts_with("application 9 UDP/DTLS/SCTP webrtc-datachannel"));
        assert!(sdp.contains("a=group:BUNDLE 0 1 2\r\n"));
        assert!(sdp.contains("a=end-of-candidates"));
        assert!(!sdp.to_lowercase().contains(" fe80:"));
        assert_eq!(peer.channel.label(), "skydive_v1");
        assert!(peer.channel.ordered());
        assert_eq!(peer.channel.max_retransmits(), None);
        assert_eq!(peer.channel.max_packet_lifetime(), None);
    }

    #[test]
    fn an_answer_must_take_the_video() {
        let takes = |port: u16, codec: &str| {
            let sdp = format!(
                "v=0\r\no=- 1 1 IN IP4 0.0.0.0\r\ns=-\r\nt=0 0\r\n\
                 m=audio 9 UDP/TLS/RTP/SAVPF 96\r\na=rtpmap:96 H264/90000\r\n\
                 m=video {port} UDP/TLS/RTP/SAVPF 97\r\na=rtpmap:97 {codec}\r\n"
            );
            takes_h264(&RTCSessionDescription::answer(sdp).unwrap()).unwrap()
        };
        assert!(takes(9, "H264/90000"));
        assert!(takes(9, "h264/90000"));
        assert!(!takes(0, "H264/90000"));
        assert!(!takes(9, "VP8/90000"));
    }
}
