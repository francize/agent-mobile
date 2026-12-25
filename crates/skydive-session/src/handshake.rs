//! The one HTTP request that starts a session: our WebRTC offer goes up, the answer comes back.
use crate::credentials::Credentials;
use reqwest::{Client, StatusCode};
use serde::Deserialize;
use serde_json::json;

pub(crate) const SERVICE_URL: &str = "https://chatgpt.com/realtime/sd";
pub(crate) const RATE_LIMIT_EXCEEDED: &str = "rate_limit_exceeded";

#[derive(Debug)]
pub(crate) enum HandshakeError {
    /// Nothing reached the service, so asking again is safe.
    NeverConnected(reqwest::Error),
    /// The service may have started a session.
    Broken(reqwest::Error),
    /// `limit` when the body names the usage limit. Nothing else of it is kept.
    Status { status: StatusCode, limit: bool },
    /// Created, but the answer cannot be read.
    Format,
}

#[derive(Deserialize)]
struct Created {
    transport: Transport,
}

#[derive(Deserialize)]
struct Transport {
    sdp: String,
}

/// Asks once and gives the SDP answer.
pub(crate) async fn request(
    client: &Client,
    url: &str,
    credentials: &Credentials,
    offer: &str,
) -> Result<String, HandshakeError> {
    // The service checks the form strictly: a field it does not know is an error. It knows
    // desktops only, so a phone passes as a Mac.
    let body = json!({
        "session": {
            "type": "skydive",
            "model": "sd-fast",
            "computer": {
                "platform": "macos",
                "reasoning_effort": "low",
                "drawing": {"supported": []},
                "previews": [],
                "timing": {"client_action_freshness": 1},
            },
        },
        "transport": {"type": "webrtc", "sdp": offer},
    });
    let request = client
        .post(url)
        .bearer_auth(&credentials.access_token)
        .header("ChatGPT-Account-ID", &credentials.account_id)
        .header("X-Skydive-Preview", "1")
        .json(&body);
    let response = request.send().await.map_err(|e| {
        if e.is_connect() && !e.is_timeout() {
            HandshakeError::NeverConnected(e)
        } else {
            HandshakeError::Broken(e)
        }
    })?;
    let status = response.status();
    let body = response.bytes().await.map_err(HandshakeError::Broken)?;
    if status != StatusCode::CREATED {
        let limit = status == StatusCode::TOO_MANY_REQUESTS
            || String::from_utf8_lossy(&body).contains(RATE_LIMIT_EXCEEDED);
        return Err(HandshakeError::Status { status, limit });
    }
    let created: Created = serde_json::from_slice(&body).map_err(|_| HandshakeError::Format)?;
    Ok(created.transport.sdp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::serve_http;
    use serde_json::Value;
    use tokio::net::TcpListener;

    async fn ask(
        status: &'static str,
        body: &str,
    ) -> (Result<String, HandshakeError>, Vec<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/sd", listener.local_addr().unwrap());
        let requests = serve_http(listener, status, body.into());
        let credentials = Credentials {
            access_token: "secret".into(),
            refresh_token: None,
            account_id: "acct".into(),
            expires_at: 0,
            plan_type: None,
            email: None,
        };
        let client = crate::http::client().unwrap();
        let answer = request(&client, &url, &credentials, "v=0\r\n").await;
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 1, "never repeated here");
        let (line, body, headers) = requests[0].clone();
        (answer, vec![line, body, headers])
    }

    /// The service rejects a field it does not know, so this is the whole request.
    #[tokio::test]
    async fn the_request_has_exactly_the_known_form() {
        let created = json!({"session": {"id": "s"}, "transport": {"sdp": "answer"}, "new": 1});
        let (answer, sent) = ask("201 Created", &created.to_string()).await;
        assert_eq!(answer.unwrap(), "answer");
        assert_eq!(sent[0], "POST /sd HTTP/1.1");
        let expected = json!({
            "session": {"type": "skydive", "model": "sd-fast", "computer": {
                "platform": "macos", "reasoning_effort": "low", "drawing": {"supported": []},
                "previews": [], "timing": {"client_action_freshness": 1}}},
            "transport": {"type": "webrtc", "sdp": "v=0\r\n"},
        });
        assert_eq!(serde_json::from_str::<Value>(&sent[1]).unwrap(), expected);
        let headers = sent[2].to_lowercase();
        for header in [
            "authorization: bearer secret",
            "chatgpt-account-id: acct",
            "x-skydive-preview: 1",
            "content-type: application/json",
            concat!("user-agent: agentmobile/", env!("CARGO_PKG_VERSION")),
        ] {
            assert!(headers.lines().any(|line| line == header), "{header}");
        }
    }

    #[tokio::test]
    async fn a_failure_keeps_the_status_and_nothing_of_the_body() {
        for (status, body, code, limited) in [
            ("401 Unauthorized", "private", 401, false),
            ("429 Too Many Requests", "", 429, true),
            ("400 Bad Request", "a rate_limit_exceeded b", 400, true),
            ("200 OK", "{}", 200, false),
            ("302 Found\r\nLocation: /elsewhere", "", 302, false),
        ] {
            let error = ask(status, body).await.0.unwrap_err();
            assert!(!format!("{error:?}").contains("private"));
            let HandshakeError::Status { status, limit } = error else {
                panic!("{error:?}");
            };
            assert_eq!((status.as_u16(), limit), (code, limited));
        }
        for incomplete in ["not json", "{}", r#"{"transport": {"sdp": 5}}"#] {
            let error = ask("201 Created", incomplete).await.0.unwrap_err();
            assert!(matches!(error, HandshakeError::Format), "{incomplete}");
        }
        let error = ask("", "").await.0.unwrap_err();
        assert!(matches!(error, HandshakeError::Broken(_)));
    }
}
