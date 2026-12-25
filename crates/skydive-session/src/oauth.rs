//! Sign-in through the browser: OAuth 2 with PKCE (RFC 7636) and a callback to this Mac.
use crate::{
    credentials::{Credentials, now},
    http,
};
use anyhow::{Context, Result, anyhow};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use reqwest::Url;
use sha2::{Digest, Sha256};
use std::{net::Ipv4Addr, path::Path, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinSet,
    time::timeout,
};
use uuid::Uuid;

pub(crate) const TOKEN_URL: &str = "https://auth.openai.com/oauth/token";
const AUTHORIZE_URL: &str = "https://auth.openai.com/oauth/authorize";
/// The public client of OpenAI's Codex command line tool. It has no secret, and its callback
/// address is registered with the service.
const CLIENT_ID: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
const CALLBACK_PORT: u16 = 1455;
const CALLBACK_PATH: &str = "/auth/callback";
/// The last one asks for a refresh token.
const SCOPE: &str = "openid profile email offline_access";
/// Cookies that other local servers left for `localhost` come along and can be large.
const LONGEST_HEAD: usize = 64 * 1024;
const REPLY_TIMEOUT: Duration = Duration::from_secs(2);

/// Where to sign in. Only tests use another place.
pub(crate) struct Provider {
    pub authorize_url: String,
    pub token_url: String,
    /// 0 picks a free port.
    pub callback_port: u16,
}

impl Default for Provider {
    fn default() -> Self {
        Self {
            authorize_url: AUTHORIZE_URL.into(),
            token_url: TOKEN_URL.into(),
            callback_port: CALLBACK_PORT,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum TokenError {
    #[error("ChatGPT refused the sign-in (HTTP {0})")]
    Status(u16),
    #[error("could not reach ChatGPT")]
    Network(#[source] reqwest::Error),
    #[error("ChatGPT answered the sign-in in an unknown format")]
    Format,
    #[error("{0:#}")]
    Setup(anyhow::Error),
}

/// Renews a sign-in. Does not store the result.
pub(crate) async fn refresh(
    stored: &Credentials,
    refresh_token: &str,
    token_url: &str,
) -> Result<Credentials, TokenError> {
    let form = [
        ("grant_type", "refresh_token"),
        ("client_id", CLIENT_ID),
        ("refresh_token", refresh_token),
    ];
    request(token_url, &form, Some(stored)).await
}

/// Asks once. A code works only once, and so may a refresh token.
async fn request(
    token_url: &str,
    form: &[(&str, &str)],
    previous: Option<&Credentials>,
) -> Result<Credentials, TokenError> {
    let client = http::client().map_err(TokenError::Setup)?;
    let request = client.post(token_url).form(form);
    let response = request.send().await.map_err(TokenError::Network)?;
    if !response.status().is_success() {
        return Err(TokenError::Status(response.status().as_u16()));
    }
    let body = response.bytes().await.map_err(TokenError::Network)?;
    let grant = serde_json::from_slice(&body).map_err(|_| TokenError::Format)?;
    Credentials::granted(grant, previous, now()).ok_or(TokenError::Format)
}

/// Waits for the browser. Dropping it frees the callback port.
pub(crate) struct SignIn {
    listener: TcpListener,
    /// The page to open.
    pub url: String,
    token_url: String,
    redirect_uri: String,
    verifier: String,
    state: String,
}

/// What a request to the callback port turns out to be.
#[derive(Debug, PartialEq)]
enum Callback {
    /// Something else that browsers ask for.
    Elsewhere,
    /// The answer to a sign-in that is not this one.
    Foreign,
    Refused(String),
    Code(String),
}

impl SignIn {
    /// Listens before anyone can open the page.
    pub async fn begin(provider: &Provider) -> Result<Self> {
        let port = provider.callback_port;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
            .await
            .with_context(|| {
                format!("port {port} is in use, perhaps by another sign-in that is waiting")
            })?;
        let port = listener.local_addr()?.port();
        let redirect_uri = format!("http://localhost:{port}{CALLBACK_PATH}");
        let state = random();
        let verifier = random() + &random();
        let challenge = challenge(&verifier);
        let parameters = [
            ("response_type", "code"),
            ("client_id", CLIENT_ID),
            ("redirect_uri", &redirect_uri),
            ("scope", SCOPE),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("id_token_add_issuer", "true"),
            ("state", &state),
        ];
        let url = Url::parse_with_params(&provider.authorize_url, parameters)?;
        Ok(Self {
            listener,
            // Every server reads %20 as a space, but not every one reads + so.
            url: url.as_str().replace('+', "%20"),
            token_url: provider.token_url.clone(),
            redirect_uri,
            verifier,
            state,
        })
    }

    /// Stores the sign-in and only then tells the browser that it worked. `wait` bounds the time
    /// until the browser comes back.
    pub async fn complete(self, file: &Path, wait: Duration) -> Result<()> {
        let (mut browser, answer) = timeout(wait, self.answer())
            .await
            .map_err(|_| anyhow!("the sign-in in the browser took too long"))??;
        let result = match answer {
            Ok(code) => self.finish(&code, file).await,
            Err(reason) => Err(anyhow!("ChatGPT did not sign you in: {reason}")),
        };
        let (status, page) = match &result {
            Ok(()) => ("200 OK", page(DONE, "")),
            Err(e) => ("400 Bad Request", page(FAILED, &e.to_string())),
        };
        reply(&mut browser, status, &page).await;
        result
    }

    async fn finish(&self, code: &str, file: &Path) -> Result<()> {
        let form = [
            ("grant_type", "authorization_code"),
            ("client_id", CLIENT_ID),
            ("code", code),
            ("redirect_uri", &self.redirect_uri),
            ("code_verifier", &self.verifier),
        ];
        request(&self.token_url, &form, None).await?.save(file)
    }

    /// The browser's answer to this sign-in: a code or the reason why there is none. Connections
    /// are read side by side, because browsers open some that they never use.
    async fn answer(&self) -> Result<(TcpStream, Result<String, String>)> {
        let mut readers = JoinSet::new();
        loop {
            let read = tokio::select! {
                connection = self.listener.accept() => {
                    readers.spawn(read_request(connection?.0));
                    continue;
                }
                Some(read) = readers.join_next() => read,
            };
            let Ok(Some((mut browser, request))) = read else {
                continue;
            };
            match self.understand(&request) {
                Callback::Code(code) => return Ok((browser, Ok(code))),
                Callback::Refused(reason) => return Ok((browser, Err(reason))),
                Callback::Foreign => {
                    reply(&mut browser, "400 Bad Request", &page(FOREIGN, "")).await;
                }
                Callback::Elsewhere => reply(&mut browser, "404 Not Found", "").await,
            }
        }
    }

    /// The state comes first: without it any page or program could end the sign-in.
    fn understand(&self, request: &str) -> Callback {
        let mut words = request.split(' ');
        let (Some("GET"), Some(target)) = (words.next(), words.next()) else {
            return Callback::Elsewhere;
        };
        let url = match Url::parse(&format!("http://localhost{target}")) {
            Ok(url) if url.path() == CALLBACK_PATH => url,
            _ => return Callback::Elsewhere,
        };
        let field = |name: &str| {
            url.query_pairs()
                .find(|(key, value)| key == name && !value.is_empty())
                .map(|(_, value)| value.into_owned())
        };
        if field("state").as_ref() != Some(&self.state) {
            return Callback::Foreign;
        }
        if let Some(error) = field("error") {
            return Callback::Refused(field("error_description").unwrap_or(error));
        }
        field("code").map_or_else(
            || Callback::Refused("the answer has no code".into()),
            Callback::Code,
        )
    }
}

/// 122 bits from the system, as 32 letters and digits.
fn random() -> String {
    Uuid::new_v4().simple().to_string()
}

fn challenge(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier))
}

/// The first line, once all headers are there. None for a connection without a request.
async fn read_request(mut stream: TcpStream) -> Option<(TcpStream, String)> {
    let mut head = Vec::new();
    while !head.windows(4).any(|end| end == b"\r\n\r\n") {
        let more = stream.read_buf(&mut head).await.ok()?;
        if more == 0 || head.len() > LONGEST_HEAD {
            return None;
        }
    }
    let line = head.split(|&byte| byte == b'\r').next()?;
    Some((stream, String::from_utf8_lossy(line).into_owned()))
}

/// A browser that no longer listens changes nothing.
async fn reply(browser: &mut TcpStream, status: &str, body: &str) {
    let length = body.len();
    let text = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {length}\r\nConnection: close\r\n\r\n{body}"
    );
    let write = async {
        browser.write_all(text.as_bytes()).await?;
        browser.shutdown().await
    };
    if !matches!(timeout(REPLY_TIMEOUT, write).await, Ok(Ok(()))) {
        tracing::debug!("the browser did not take the answer");
    }
}

/// English and Chinese.
type Message = [&'static str; 2];
const DONE: Message = [
    "Signed in. You can close this page and return to AgentMobile.",
    "已登录。可以关闭此页面，回到 AgentMobile。",
];
const FAILED: Message = [
    "Sign-in failed. Return to AgentMobile and try again.",
    "登录失败。请回到 AgentMobile 重试。",
];
const FOREIGN: Message = [
    "This page belongs to an earlier sign-in. Please use the newest one.",
    "此页面属于之前的一次登录，请使用最新打开的页面。",
];

fn page([english, chinese]: Message, detail: &str) -> String {
    let detail = escape(detail);
    format!(
        "<!doctype html><meta charset=utf-8><title>AgentMobile</title>\
         <body style=\"font:16px system-ui;margin:4rem;color-scheme:light dark\">\
         <p>{english}<p lang=zh-Hans>{chinese}<p><small>{detail}</small>"
    )
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::serve_http;
    use serde_json::json;
    use std::collections::HashMap;

    const WAIT: Duration = Duration::from_secs(5);

    #[test]
    fn the_challenge_matches_the_example_of_the_standard() {
        let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
        let expected = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";
        assert_eq!(challenge(verifier), expected);
    }

    fn fields(form: &str) -> HashMap<String, String> {
        let url = Url::parse(&format!("http://localhost/?{form}")).unwrap();
        url.query_pairs().into_owned().collect()
    }

    async fn waiting(token_url: &str) -> SignIn {
        let provider = Provider {
            token_url: token_url.into(),
            callback_port: 0,
            ..Provider::default()
        };
        SignIn::begin(&provider).await.unwrap()
    }

    fn port(login: &SignIn) -> u16 {
        login.listener.local_addr().unwrap().port()
    }

    #[tokio::test]
    async fn the_page_asks_for_what_the_service_expects() {
        let login = waiting("").await;
        let (page, query) = login.url.split_once('?').unwrap();
        assert_eq!(page, "https://auth.openai.com/oauth/authorize");
        assert!(!query.contains('+'));
        let fields = fields(query);
        let redirect = format!("http://localhost:{}/auth/callback", port(&login));
        let (state, challenge) = (login.state.clone(), challenge(&login.verifier));
        let expected = [
            ("response_type", "code"),
            ("client_id", "app_EMoamEEZ73f0CkXaXp7hrann"),
            ("redirect_uri", &redirect),
            ("scope", "openid profile email offline_access"),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("id_token_add_issuer", "true"),
            ("state", &state),
        ];
        assert_eq!(fields.len(), expected.len());
        for (name, value) in expected {
            assert_eq!(fields[name], value, "{name}");
        }
        // RFC 7636: 43 to 128 characters.
        assert!((43..=128).contains(&login.verifier.len()));
        let other = waiting("").await;
        assert!(other.state != login.state && other.verifier != login.verifier);
        assert_eq!(Provider::default().callback_port, 1455);
    }

    #[tokio::test]
    async fn requests_are_told_apart() {
        let login = waiting("").await;
        let ask = |query: &str| {
            let query = query.replace("STATE", &login.state);
            login.understand(&format!("GET /auth/callback?{query} HTTP/1.1"))
        };
        let refused = |reason: &str| Callback::Refused(reason.into());
        assert_eq!(
            ask("code=a%2Bb%3D+c&state=STATE"),
            Callback::Code("a+b= c".into())
        );
        assert_eq!(
            ask("state=STATE&error=access_denied"),
            refused("access_denied")
        );
        assert_eq!(
            ask("state=STATE&error=x&error_description=not+today&code=c"),
            refused("not today")
        );
        assert_eq!(ask("state=STATE&code="), refused("the answer has no code"));
        for foreign in [
            "code=c",
            "code=c&state=",
            "code=c&state=other",
            "error=x&state=other",
        ] {
            assert_eq!(ask(foreign), Callback::Foreign, "{foreign}");
        }
        for other in [
            "GET /favicon.ico HTTP/1.1",
            "GET /auth/callback/extra?code=c HTTP/1.1",
            "GET / HTTP/1.1",
            "POST /auth/callback?code=c HTTP/1.1",
            "nonsense",
            "",
        ] {
            assert_eq!(login.understand(other), Callback::Elsewhere, "{other}");
        }
    }

    async fn connect(port: u16) -> TcpStream {
        TcpStream::connect(("127.0.0.1", port)).await.unwrap()
    }

    /// Sends `parts` with pauses between them and gives the whole answer.
    async fn browse(port: u16, parts: &[&str]) -> String {
        let mut stream = connect(port).await;
        for part in parts {
            stream.write_all(part.as_bytes()).await.unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let mut page = String::new();
        stream.read_to_string(&mut page).await.unwrap();
        page
    }

    #[tokio::test]
    async fn the_code_is_exchanged_with_the_proof() {
        let service = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let token_url = format!("http://{}/token", service.local_addr().unwrap());
        let payload = json!({"https://api.openai.com/auth": {"chatgpt_account_id": "acct"}});
        let token = format!("e30.{}.x", URL_SAFE_NO_PAD.encode(payload.to_string()));
        let requests = serve_http(
            service,
            "200 OK",
            json!({"access_token": token}).to_string(),
        );
        let login = waiting(&token_url).await;
        let (port, state) = (port(&login), login.state.clone());
        let (redirect_uri, verifier) = (login.redirect_uri.clone(), login.verifier.clone());
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("auth.json");

        let browser = async {
            // Opened in advance and never used, as browsers do.
            let _idle = connect(port).await;
            assert!(
                browse(port, &["GET /favicon.ico HTTP/1.1\r\n\r\n"])
                    .await
                    .contains("404")
            );
            let forged = "GET /auth/callback?code=evil&state=forged HTTP/1.1\r\n\r\n";
            assert!(browse(port, &[forged]).await.starts_with("HTTP/1.1 400"));
            let line = format!("lback?code=a%2Bb&state={state} HTTP/1.1\r\nCookie: ");
            let cookie = "c".repeat(20_000);
            browse(port, &["GET /auth/cal", &line, &cookie, "\r\n\r\n"]).await
        };
        let (result, page) = tokio::join!(login.complete(&file, WAIT), browser);
        result.unwrap();
        assert!(page.starts_with("HTTP/1.1 200") && page.contains("已登录"));
        assert_eq!(Credentials::load(&file).unwrap().account_id, "acct");
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 1, "a forged answer must not be exchanged");
        assert_eq!(requests[0].0, "POST /token HTTP/1.1");
        let expected = [
            ("grant_type", "authorization_code"),
            ("client_id", CLIENT_ID),
            ("code", "a+b"),
            ("redirect_uri", &redirect_uri),
            ("code_verifier", &verifier),
        ];
        let sent = fields(&requests[0].1);
        assert_eq!(sent.len(), expected.len());
        for (name, value) in expected {
            assert_eq!(sent[name], value, "{name}");
        }
    }

    #[tokio::test]
    async fn a_refusal_ends_the_sign_in_and_cannot_inject_html() {
        let login = waiting("http://127.0.0.1:1/never").await;
        let request = format!(
            "GET /auth/callback?error=x&error_description=%3Cscript%3E&state={} HTTP/1.1\r\n\r\n",
            login.state
        );
        let port = port(&login);
        let file = Path::new("/nonexistent/auth.json");
        let parts = [request.as_str()];
        let (result, page) = tokio::join!(login.complete(file, WAIT), browse(port, &parts));
        assert!(result.unwrap_err().to_string().contains("<script>"));
        assert!(page.starts_with("HTTP/1.1 400"));
        assert!(page.contains("&lt;script&gt;") && !page.contains("<script>"));
    }

    #[tokio::test]
    async fn a_renewal_sends_the_refresh_token_and_tells_failures_apart() {
        let stored = Credentials {
            access_token: "old".into(),
            refresh_token: Some("first".into()),
            account_id: "acct".into(),
            expires_at: 1,
            plan_type: None,
            email: None,
        };
        let ask = async |status: &'static str, body: &str| {
            let service = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/token", service.local_addr().unwrap());
            let requests = serve_http(service, status, body.into());
            let result = refresh(&stored, "first", &url).await;
            let bodies: Vec<_> = requests
                .lock()
                .unwrap()
                .iter()
                .map(|r| r.1.clone())
                .collect();
            assert_eq!(bodies.len(), 1, "asked once");
            (result, fields(&bodies[0]))
        };
        let (result, sent) = ask("200 OK", r#"{"access_token": "new"}"#).await;
        assert_eq!(result.unwrap().refresh_token.as_deref(), Some("first"));
        let expected = [
            ("grant_type", "refresh_token"),
            ("client_id", CLIENT_ID),
            ("refresh_token", "first"),
        ];
        assert_eq!(
            sent,
            HashMap::from(expected.map(|(k, v)| (k.to_owned(), v.to_owned())))
        );

        assert!(matches!(
            ask("401 No", "").await.0,
            Err(TokenError::Status(401))
        ));
        assert!(matches!(
            ask("302 Found", "").await.0,
            Err(TokenError::Status(302))
        ));
        assert!(matches!(
            ask("200 OK", "<html>").await.0,
            Err(TokenError::Format)
        ));
        assert!(matches!(
            ask("200 OK", "{}").await.0,
            Err(TokenError::Format)
        ));
        assert!(matches!(ask("", "").await.0, Err(TokenError::Network(_))));
    }
}
