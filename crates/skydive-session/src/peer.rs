//! The WebRTC link to the service, and the seam that lets tests replace it.
use crate::{
    ErrorCode,
    credentials::{Credentials, now},
    handshake::{self, HandshakeError, RATE_LIMIT_EXCEEDED, SERVICE_URL},
    http,
    oauth::{self, TOKEN_URL, TokenError},
    rtc::RtcPeer,
};
use anyhow::Context;
use async_trait::async_trait;
use bytes::Bytes;
use std::{path::Path, sync::Arc};
use tokio::{
    sync::{Mutex, mpsc},
    time::{Duration, Instant, sleep, timeout},
};
use webrtc::{
    media::Sample, peer_connection::peer_connection_state::RTCPeerConnectionState as State,
    track::track_local::track_local_static_sample::TrackLocalStaticSample,
};

const OFFER_TIMEOUT: Duration = Duration::from_secs(10);
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(20);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
const RETRY_DELAY: Duration = Duration::from_millis(750);
const WRITE_TIMEOUT: Duration = Duration::from_secs(1);
/// Far more than one action's worth of messages. Overflow means the session is out of step.
const INBOUND_LIMIT: usize = 256;

/// Why a session cannot start or go on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failure {
    pub code: ErrorCode,
    pub message: String,
}

impl Failure {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// Everything that leaves this Mac goes through here.
#[async_trait]
pub(crate) trait Wire: Send + Sync {
    async fn text(&self, text: String) -> anyhow::Result<()>;
    async fn video(&self, data: Bytes, duration: Duration) -> anyhow::Result<()>;
    async fn audio(&self, data: Bytes, duration: Duration) -> anyhow::Result<()>;
    async fn close(&self);
}

/// A service message and when it arrived.
pub(crate) type Inbound = (Instant, String);

pub(crate) struct Link {
    pub wire: Arc<dyn Wire>,
    pub inbound: mpsc::Receiver<Inbound>,
    /// Yields once, with the reason, when the transport is gone.
    pub lost: mpsc::Receiver<&'static str>,
    /// The far end cannot decode: PLI or FIR.
    pub refresh: mpsc::Receiver<()>,
}

/// Bounds a write: a stalled transport is a lost one.
pub(crate) async fn written(
    write: impl Future<Output = anyhow::Result<()>>,
) -> Result<(), Failure> {
    let result = timeout(WRITE_TIMEOUT, write)
        .await
        .unwrap_or_else(|_| Err(anyhow::anyhow!("timed out")));
    result.map_err(|e| {
        tracing::warn!("transport write failed: {e:#}");
        Failure::new(ErrorCode::Network, "connection lost")
    })
}

struct RtcWire(RtcPeer);

#[async_trait]
impl Wire for RtcWire {
    async fn text(&self, text: String) -> anyhow::Result<()> {
        self.0.channel.send_text(text).await?;
        Ok(())
    }

    async fn video(&self, data: Bytes, duration: Duration) -> anyhow::Result<()> {
        // webrtc-rs adds the duration only after it has stamped a sample. So the clock goes first,
        // with an empty sample that sends nothing. Otherwise every frame would carry the time of the
        // one before, which is far off after a still screen or a pause.
        let track = &self.0.video;
        write_sample(track, Bytes::new(), duration).await?;
        write_sample(track, data, Duration::ZERO).await
    }

    async fn audio(&self, data: Bytes, duration: Duration) -> anyhow::Result<()> {
        write_sample(&self.0.audio, data, duration).await
    }

    async fn close(&self) {
        self.0.close().await;
    }
}

async fn write_sample(
    track: &TrackLocalStaticSample,
    data: Bytes,
    duration: Duration,
) -> anyhow::Result<()> {
    let sample = Sample {
        data,
        duration,
        ..Default::default()
    };
    Ok(track.write_sample(&sample).await?)
}

/// Our half of the negotiation, waiting for the other side's answer.
pub(crate) struct Offer {
    wire: RtcWire,
    inbound: mpsc::Receiver<Inbound>,
    lost: mpsc::Receiver<&'static str>,
    pub sdp: String,
}

impl Offer {
    pub async fn create() -> Result<Self, Failure> {
        let (peer, sdp) = timeout(OFFER_TIMEOUT, RtcPeer::offer())
            .await
            .context("WebRTC offer timed out")
            .flatten()
            .map_err(|e| Failure::new(ErrorCode::Network, format!("{e:#}")))?;
        let wire = RtcWire(peer);
        let (inbound, lost) = channels(&wire.0);
        Ok(Self {
            wire,
            inbound,
            lost,
            sdp,
        })
    }

    pub async fn accept(self, answer: &str) -> Result<Link, Failure> {
        let peer = &self.wire.0;
        peer.accept(answer)
            .await
            .map_err(|e| Failure::new(ErrorCode::Service, format!("{e:#}")))?;
        timeout(CONNECT_TIMEOUT, connected(peer))
            .await
            .unwrap_or(false)
            .then_some(())
            .ok_or_else(|| Failure::new(ErrorCode::Network, "could not reach the media server"))?;
        let refresh = keyframe_requests(peer).await;
        Ok(Link {
            wire: Arc::new(self.wire),
            inbound: self.inbound,
            lost: self.lost,
            refresh,
        })
    }
}

async fn connected(peer: &RtcPeer) -> bool {
    loop {
        match peer.pc.connection_state() {
            State::Connected => return true,
            State::Failed | State::Closed => return false,
            _ => sleep(Duration::from_millis(25)).await,
        }
    }
}

fn channels(peer: &RtcPeer) -> (mpsc::Receiver<Inbound>, mpsc::Receiver<&'static str>) {
    let (messages, inbound) = mpsc::channel(INBOUND_LIMIT);
    let (gone, lost) = mpsc::channel(1);
    let overflow = gone.clone();
    peer.channel.on_message(Box::new(move |message| {
        if message.is_string
            && let Ok(text) = String::from_utf8(message.data.to_vec())
            && messages.try_send((Instant::now(), text)).is_err()
        {
            let _ = overflow.try_send("too many unprocessed messages");
        }
        Box::pin(async {})
    }));
    let closed = gone.clone();
    peer.channel.on_close(Box::new(move || {
        let _ = closed.try_send("connection closed");
        Box::pin(async {})
    }));
    // Disconnected may recover, but commands held up by the outage would then run as if fresh.
    peer.pc
        .on_peer_connection_state_change(Box::new(move |state| {
            if matches!(state, State::Failed | State::Disconnected | State::Closed) {
                let _ = gone.try_send("connection lost");
            }
            Box::pin(async {})
        }));
    (inbound, lost)
}

async fn keyframe_requests(peer: &RtcPeer) -> mpsc::Receiver<()> {
    let (request, requests) = mpsc::channel(1);
    let wanted = move || {
        let _ = request.try_send(());
    };
    peer.on_keyframe_request(wanted).await;
    requests
}

/// Signs in with the stored credentials and opens a session with the service.
pub(crate) async fn connect(auth_file: &Path) -> Result<Link, Failure> {
    let credentials = credentials(auth_file, TOKEN_URL).await?;
    let offer = Offer::create().await?;
    let answer = timeout(
        HANDSHAKE_TIMEOUT,
        create_session(SERVICE_URL, &credentials, &offer.sdp),
    )
    .await
    .unwrap_or_else(|_| {
        Err(Failure::new(
            ErrorCode::Network,
            "the service did not answer in time",
        ))
    })?;
    offer.accept(&answer).await
}

/// Runs to its end even when nobody waits any more: once the service has replaced the refresh
/// token, losing its answer would mean signing in again.
pub(crate) async fn credentials(auth_file: &Path, token_url: &str) -> Result<Credentials, Failure> {
    let (file, url) = (auth_file.to_owned(), token_url.to_owned());
    tokio::spawn(async move { valid_credentials(&file, &url).await })
        .await
        .unwrap_or_else(|_| Err(refresh_failed()))
}

/// A refresh token works once, so two sessions in quick succession must not both send it.
static REFRESHING: Mutex<()> = Mutex::const_new(());

async fn valid_credentials(file: &Path, token_url: &str) -> Result<Credentials, Failure> {
    let _one_at_a_time = REFRESHING.lock().await;
    let stored = Credentials::load(file).ok_or_else(signed_out)?;
    if !stored.is_expired(now()) {
        return Ok(stored);
    }
    let token = stored.refresh_token.as_ref().ok_or_else(signed_out)?;
    let request = oauth::refresh(&stored, token, token_url);
    let fresh = timeout(SIGN_IN_TIMEOUT, request)
        .await
        .map_err(|_| Failure::new(ErrorCode::Network, "refreshing the sign-in timed out"))?
        .map_err(|e| refresh_failure(&e))?;
    // A sign-out or another account in the meantime wins.
    let current = Credentials::load(file).ok_or_else(signed_out)?;
    if current.refresh_token != stored.refresh_token {
        return Ok(current);
    }
    if let Err(e) = fresh.save(file) {
        tracing::warn!("{e}, so it is lost with this session");
    }
    Ok(fresh)
}

fn signed_out() -> Failure {
    Failure::new(ErrorCode::SignedOut, "sign in to ChatGPT again")
}

fn refresh_failed() -> Failure {
    Failure::new(ErrorCode::Service, "could not refresh the sign-in")
}

fn refresh_failure(error: &TokenError) -> Failure {
    tracing::warn!("refreshing the sign-in: {error}");
    match error {
        TokenError::Status(400 | 401) => signed_out(),
        TokenError::Status(403) => {
            Failure::new(ErrorCode::NotAllowed, "the service refused this account")
        }
        TokenError::Status(429) => Failure::new(ErrorCode::RateLimited, "usage limit reached"),
        TokenError::Network(_) => Failure::new(ErrorCode::Network, "could not refresh the sign-in"),
        TokenError::Status(_) | TokenError::Format | TokenError::Setup(_) => refresh_failed(),
    }
}

/// Trades our offer for the service's answer.
/// Only a connection that was never established is retried, once. An HTTP response, a request
/// that may have reached the service or a running session is never repeated.
async fn create_session(
    url: &str,
    credentials: &Credentials,
    offer: &str,
) -> Result<String, Failure> {
    let client = http::client().map_err(|e| Failure::new(ErrorCode::Network, format!("{e:#}")))?;
    let attempt = || handshake::request(&client, url, credentials, offer);
    let answer = match attempt().await {
        Err(HandshakeError::NeverConnected(_)) => {
            tracing::warn!("connection failed before session creation, retrying once");
            sleep(RETRY_DELAY).await;
            attempt().await
        }
        answer => answer,
    };
    answer.map_err(handshake_failure)
}

fn handshake_failure(error: HandshakeError) -> Failure {
    let (status, limit) = match error {
        HandshakeError::NeverConnected(e) | HandshakeError::Broken(e) => {
            tracing::warn!("handshake failed: {:#}", anyhow::Error::from(e));
            return Failure::new(ErrorCode::Network, "could not reach the service");
        }
        HandshakeError::Format => {
            let message = "the service answered in an unknown format";
            return Failure::new(ErrorCode::Service, message);
        }
        HandshakeError::Status { status, limit } => (status.as_u16(), limit),
    };
    match status {
        401 => signed_out(),
        403 => {
            let message = "the service refused to start a session (HTTP 403). \
                           The reason is not always the subscription";
            Failure::new(ErrorCode::NotAllowed, message)
        }
        _ if limit => Failure::new(ErrorCode::RateLimited, "usage limit reached"),
        _ => {
            let message = format!("the service answered HTTP {status}");
            Failure::new(ErrorCode::Service, message)
        }
    }
}

/// Data channel errors that end the session. All others are reported by the service and survived.
pub(crate) fn fatal_service_error(code: &str) -> Option<Failure> {
    Some(match code {
        RATE_LIMIT_EXCEEDED => Failure::new(ErrorCode::RateLimited, "usage limit reached"),
        "unauthorized" | "authentication_error" | "invalid_token" | "token_expired" => {
            Failure::new(ErrorCode::SignedOut, "sign in to ChatGPT again")
        }
        "forbidden" | "permission_denied" => {
            Failure::new(ErrorCode::NotAllowed, "the service refused this account")
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::serve_http;
    use serde_json::json;
    use tokio::net::TcpListener;

    fn account() -> Credentials {
        Credentials {
            access_token: "token".into(),
            refresh_token: None,
            account_id: "account".into(),
            expires_at: 0,
            plan_type: None,
            email: None,
        }
    }

    fn created() -> String {
        json!({"session": {"id": "s"}, "transport": {"type": "webrtc", "sdp": "answer"}})
            .to_string()
    }

    async fn listen() -> (TcpListener, String) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/sd", listener.local_addr().unwrap());
        (listener, url)
    }

    #[tokio::test]
    async fn the_answer_comes_from_a_created_session() {
        let (listener, url) = listen().await;
        let requests = serve_http(listener, "201 Created", created());
        let answer = create_session(&url, &account(), "offer").await;
        assert_eq!(answer, Ok("answer".into()));
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        let body: serde_json::Value = serde_json::from_str(&requests[0].1).unwrap();
        assert_eq!(body["transport"]["sdp"], "offer");
    }

    #[tokio::test]
    async fn responses_map_to_codes_and_are_never_retried() {
        for (status, body, code) in [
            ("401 Unauthorized", "", ErrorCode::SignedOut),
            ("403 Forbidden", "plan", ErrorCode::NotAllowed),
            ("429 Too Many Requests", "", ErrorCode::RateLimited),
            (
                "400 Bad Request",
                "rate_limit_exceeded",
                ErrorCode::RateLimited,
            ),
            (
                "500 Internal Server Error",
                "secret detail",
                ErrorCode::Service,
            ),
            ("200 OK", "{}", ErrorCode::Service),
            ("201 Created", "not json", ErrorCode::Service),
            // Sent, but nobody knows whether it was received.
            ("", "", ErrorCode::Network),
        ] {
            let (listener, url) = listen().await;
            let requests = serve_http(listener, status, body.into());
            let failure = create_session(&url, &account(), "offer").await.unwrap_err();
            assert_eq!(failure.code, code, "{status}");
            assert!(!failure.message.contains("secret"));
            assert_eq!(requests.lock().unwrap().len(), 1, "{status}");
        }
    }

    #[tokio::test]
    async fn a_connection_that_never_was_is_tried_once_more() {
        let (listener, url) = listen().await;
        let address = listener.local_addr().unwrap();
        drop(listener);
        let began = Instant::now();
        let failure = create_session(&url, &account(), "offer").await.unwrap_err();
        assert_eq!(failure.code, ErrorCode::Network);
        assert!(began.elapsed() >= RETRY_DELAY);
        // Windows knocks for two seconds before it takes a closed port for closed.
        assert!(cfg!(windows) || began.elapsed() < RETRY_DELAY * 2);

        let server = async {
            sleep(RETRY_DELAY / 2).await;
            let listener = TcpListener::bind(address).await.unwrap();
            serve_http(listener, "201 Created", created())
        };
        let account = account();
        let (answer, _) = tokio::join!(create_session(&url, &account, "offer"), server);
        assert_eq!(answer, Ok("answer".into()));
    }

    #[tokio::test]
    async fn no_usable_credentials_means_signed_out() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("auth.json");
        let credentials = |file: &Path| {
            let file = file.to_owned();
            async move { credentials(&file, "http://127.0.0.1:1/never").await }
        };
        assert_eq!(
            credentials(&file).await.unwrap_err().code,
            ErrorCode::SignedOut
        );
        std::fs::write(&file, "{").unwrap();
        assert_eq!(
            credentials(&file).await.unwrap_err().code,
            ErrorCode::SignedOut
        );
        let expired = Credentials {
            expires_at: 1,
            ..account()
        };
        expired.save(&file).unwrap();
        let failure = credentials(&file).await.unwrap_err();
        assert_eq!(failure.code, ErrorCode::SignedOut);
        let path = directory.path().to_string_lossy().into_owned();
        assert!(!failure.message.contains(&path));
        account().save(&file).unwrap();
        assert_eq!(credentials(&file).await.unwrap().account_id, "account");
        // The public entry point fails the same way, before anything is sent.
        std::fs::remove_file(&file).unwrap();
        let failure = connect(&file).await.err().unwrap();
        assert_eq!(failure.code, ErrorCode::SignedOut);
    }

    fn expired(refresh_token: &str) -> Credentials {
        Credentials {
            refresh_token: Some(refresh_token.into()),
            expires_at: 1,
            ..account()
        }
    }

    fn renewed() -> String {
        json!({"access_token": "new", "refresh_token": "second", "expires_in": 3600}).to_string()
    }

    /// Only a refused token asks the user to sign in again. Anything else can be retried.
    #[tokio::test]
    async fn a_failed_refresh_says_what_helps() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("auth.json");
        expired("first").save(&file).unwrap();
        for (status, code) in [
            ("400 Bad Request", ErrorCode::SignedOut),
            ("401 Unauthorized", ErrorCode::SignedOut),
            ("403 Forbidden", ErrorCode::NotAllowed),
            ("429 Too Many Requests", ErrorCode::RateLimited),
            ("503 Service Unavailable", ErrorCode::Service),
            ("", ErrorCode::Network),
        ] {
            let (listener, url) = listen().await;
            serve_http(listener, status, String::new());
            let failure = credentials(&file, &url).await.unwrap_err();
            assert_eq!(failure.code, code, "{status}");
            let kept = Credentials::load(&file).unwrap();
            assert_eq!(kept.refresh_token.as_deref(), Some("first"));
        }
    }

    #[tokio::test]
    async fn closing_the_bar_during_a_refresh_keeps_the_new_sign_in() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("auth.json");
        expired("first").save(&file).unwrap();
        let (listener, url) = listen().await;
        // The user gives up before the service answers.
        assert!(
            timeout(Duration::from_millis(50), credentials(&file, &url))
                .await
                .is_err()
        );
        let requests = serve_http(listener, "200 OK", renewed());
        // The next start waits for the first refresh instead of sending the used token.
        let next = credentials(&file, &url).await.unwrap();
        assert_eq!(next.access_token, "new");
        assert_eq!(requests.lock().unwrap().len(), 1);
        let saved = Credentials::load(&file).unwrap();
        assert_eq!(saved.refresh_token.as_deref(), Some("second"));
    }

    #[tokio::test]
    async fn a_sign_out_during_a_refresh_stays_signed_out() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("auth.json");
        expired("first").save(&file).unwrap();
        let (listener, url) = listen().await;
        let refresh = {
            let (file, url) = (file.clone(), url.clone());
            tokio::spawn(async move { credentials(&file, &url).await })
        };
        sleep(Duration::from_millis(50)).await;
        std::fs::remove_file(&file).unwrap();
        serve_http(listener, "200 OK", renewed());
        let failure = refresh.await.unwrap().unwrap_err();
        assert_eq!(failure.code, ErrorCode::SignedOut);
        assert!(!file.exists(), "the sign-in must not come back");
    }

    #[tokio::test]
    async fn an_unusable_answer_is_a_service_error() {
        let offer = Offer::create().await.unwrap();
        assert!(offer.sdp.contains("H264/90000"));
        let failure = offer.accept("v=0\r\n").await.err().unwrap();
        assert_eq!(failure.code, ErrorCode::Service);
    }
}
