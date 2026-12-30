//! ChatGPT sign-in. Tokens never leave this module: callers see `AccountStatus` only.
use crate::{
    credentials::{self, Credentials},
    oauth::{Provider, SignIn},
};
use anyhow::Result;
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountStatus {
    pub signed_in: bool,
    pub email: Option<String>,
    pub plan: Option<String>,
}

/// Shared with the sky4iphone command line tool, so an existing sign-in keeps working.
/// Its directory is private to this file: saving makes it accessible to the owner only.
pub fn default_auth_file() -> PathBuf {
    std::env::home_dir()
        .unwrap_or_default()
        .join(".sky4iphone/auth.json")
}

/// Signed in means the token is valid or can be refreshed. An unreadable file is signed out.
pub fn status(auth_file: &Path) -> AccountStatus {
    match Credentials::load(auth_file) {
        Some(stored)
            if !stored.is_expired(credentials::now()) || stored.refresh_token.is_some() =>
        {
            AccountStatus {
                signed_in: true,
                email: stored.email,
                plan: stored.plan_type,
            }
        }
        _ => AccountStatus::default(),
    }
}

/// A sign-in waiting for the browser. Dropping it cancels and frees the callback port.
pub struct PendingLogin(SignIn);

/// Listens on the fixed local callback port, so only one sign-in can wait at a time.
pub async fn begin_login() -> Result<PendingLogin> {
    begin_login_with(&Provider::default()).await
}

async fn begin_login_with(provider: &Provider) -> Result<PendingLogin> {
    Ok(PendingLogin(SignIn::begin(provider).await?))
}

impl PendingLogin {
    /// The page the user must open.
    pub fn url(&self) -> &str {
        &self.0.url
    }

    pub async fn complete(self, auth_file: &Path, timeout: Duration) -> Result<AccountStatus> {
        self.0.complete(auth_file, timeout).await?;
        Ok(status(auth_file))
    }
}

/// Forgets the local credentials. The service has no revocation call. Already signed out is fine.
pub fn logout(auth_file: &Path) -> Result<()> {
    credentials::delete(auth_file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::serve_http;
    use serde_json::json;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::{TcpListener, TcpStream},
    };

    /// Account "acct", plan "pro", a@example.com. Unsigned.
    const TOKEN: &str = "e30.eyJodHRwczovL2FwaS5vcGVuYWkuY29tL2F1dGgiOnsiY2hhdGdwdF9hY2NvdW50X2lkIjoiYWNjdCIsImNoYXRncHRfcGxhbl90eXBlIjoicHJvIn0sImVtYWlsIjoiYUBleGFtcGxlLmNvbSJ9.x";
    const WAIT: Duration = Duration::from_secs(5);

    fn stored(file: &Path, expires_at: i64, refresh_token: Option<&str>) {
        let credentials = json!({
            "access_token": "secret", "refresh_token": refresh_token, "account_id": "acct",
            "expires_at": expires_at, "plan_type": "pro", "email": "a@example.com",
        });
        std::fs::write(file, credentials.to_string()).unwrap();
    }

    #[test]
    fn status_follows_the_stored_credentials() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("auth.json");
        assert_eq!(status(&file), AccountStatus::default());
        std::fs::write(&file, "garbage").unwrap();
        assert_eq!(status(&file), AccountStatus::default());
        for (expires_at, refresh_token, signed_in) in [
            (i64::MAX, None, true),
            (1, Some("again"), true),
            (1, None, false),
        ] {
            stored(&file, expires_at, refresh_token);
            let expected = AccountStatus {
                signed_in,
                email: signed_in.then(|| "a@example.com".into()),
                plan: signed_in.then(|| "pro".into()),
            };
            assert_eq!(status(&file), expected);
        }
    }

    #[test]
    fn logout_forgets_and_may_be_repeated() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("auth.json");
        stored(&file, i64::MAX, None);
        logout(&file).unwrap();
        assert!(!file.exists());
        logout(&file).unwrap();
        assert!(!status(&file).signed_in);
    }

    /// A sign-in page and token service on this Mac, on free ports.
    async fn pending(tokens: &'static str, body: String) -> PendingLogin {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let token_url = format!("http://{}/token", listener.local_addr().unwrap());
        serve_http(listener, tokens, body);
        let provider = Provider {
            authorize_url: "http://127.0.0.1/authorize".into(),
            token_url,
            callback_port: 0,
        };
        begin_login_with(&provider).await.unwrap()
    }

    fn parameter<'a>(url: &'a str, name: &str) -> &'a str {
        let (_, rest) = url.split_once(&format!("{name}=")).unwrap();
        rest.split('&').next().unwrap()
    }

    fn port(url: &str) -> u16 {
        let digits = parameter(url, "redirect_uri").split(|c: char| !c.is_ascii_digit());
        digits.filter_map(|n| n.parse().ok()).max().unwrap()
    }

    /// What the browser does after the user agreed.
    async fn redirect(port: u16, state: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let request = format!("GET /auth/callback?code=c&state={state} HTTP/1.1\r\n\r\n");
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut page = String::new();
        stream.read_to_string(&mut page).await.unwrap();
        page
    }

    #[tokio::test]
    async fn sign_in_stores_credentials_and_reports_the_account() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("private/auth.json");
        let tokens = json!({"access_token": TOKEN, "refresh_token": "r", "expires_in": 3600});
        let login = pending("200 OK", tokens.to_string()).await;
        let (port, state) = (
            port(login.url()),
            parameter(login.url(), "state").to_owned(),
        );
        let (account, page) = tokio::join!(login.complete(&file, WAIT), redirect(port, &state));
        assert!(page.starts_with("HTTP/1.1 200"));
        let expected = AccountStatus {
            signed_in: true,
            email: Some("a@example.com".into()),
            plan: Some("pro".into()),
        };
        assert_eq!(account.unwrap(), expected);
        assert_eq!(status(&file), expected);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[tokio::test]
    async fn a_failed_sign_in_stores_nothing() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("auth.json");

        let login = pending("500 Internal Server Error", String::new()).await;
        let (port_a, state) = (
            port(login.url()),
            parameter(login.url(), "state").to_owned(),
        );
        let (result, _) = tokio::join!(login.complete(&file, WAIT), redirect(port_a, &state));
        assert!(result.is_err());

        let login = pending("200 OK", String::new()).await;
        let port_b = port(login.url());
        // A forged answer is turned away, and the sign-in goes on waiting for the real one.
        let brief = Duration::from_millis(300);
        let (result, page) = tokio::join!(login.complete(&file, brief), redirect(port_b, "forged"));
        assert!(page.starts_with("HTTP/1.1 400"));
        assert!(result.is_err());

        let login = pending("200 OK", String::new()).await;
        assert!(
            login
                .complete(&file, Duration::from_millis(50))
                .await
                .is_err()
        );
        assert!(!file.exists());
    }

    #[tokio::test]
    async fn a_cancelled_sign_in_frees_the_port() {
        let login = pending("200 OK", String::new()).await;
        let port = port(login.url());
        let provider = Provider {
            callback_port: port,
            ..Default::default()
        };
        assert!(begin_login_with(&provider).await.is_err());
        drop(login);
        assert!(begin_login_with(&provider).await.is_ok());
    }
}
