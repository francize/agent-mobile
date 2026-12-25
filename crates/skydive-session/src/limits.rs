//! How much of the ChatGPT plan is used up. Skydive shares it with Codex and ChatGPT Work.
//! OpenAI does not document the request. It is the one Codex makes, read the way magpie reads it.
use crate::{credentials::now, http, oauth::TOKEN_URL, peer::credentials};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{path::Path, time::Duration};

const USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";
const TIMEOUT: Duration = Duration::from_secs(15);

/// One allowance. Which ones an account has depends on its plan, so nothing here names one.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LimitWindow {
    pub seconds: u64,
    /// Percent, 0 to 100.
    pub used: f64,
    /// Unix time.
    pub resets_at: Option<i64>,
}

#[derive(Deserialize)]
struct Usage {
    rate_limit: Option<RateLimit>,
}

#[derive(Deserialize)]
struct RateLimit {
    primary_window: Option<Window>,
    secondary_window: Option<Window>,
}

#[derive(Deserialize)]
struct Window {
    used_percent: f64,
    limit_window_seconds: Option<u64>,
    reset_at: Option<i64>,
    reset_after_seconds: Option<i64>,
}

/// Shortest first. Empty for an account without such limits.
pub async fn read(auth_file: &Path) -> Result<Vec<LimitWindow>> {
    read_from(USAGE_URL, auth_file, TOKEN_URL).await
}

async fn read_from(url: &str, auth_file: &Path, token_url: &str) -> Result<Vec<LimitWindow>> {
    let credentials = credentials(auth_file, token_url)
        .await
        .map_err(|failure| anyhow::anyhow!(failure.message))?;
    let response = http::client()?
        .get(url)
        .timeout(TIMEOUT)
        .bearer_auth(&credentials.access_token)
        .header("ChatGPT-Account-ID", &credentials.account_id)
        .send()
        .await
        .context("could not reach the service")?;
    let status = response.status();
    ensure!(status == 200, "the service answered HTTP {status}");
    let body = response.bytes().await.context("the answer broke off")?;
    let usage: Usage = serde_json::from_slice(&body).context("unknown format")?;
    Ok(windows(usage, now()))
}

fn windows(usage: Usage, now: i64) -> Vec<LimitWindow> {
    let Some(limit) = usage.rate_limit else {
        return Vec::new();
    };
    let known = |window: Window| {
        Some(LimitWindow {
            seconds: window.limit_window_seconds.filter(|&s| s > 0)?,
            used: window.used_percent.clamp(0.0, 100.0),
            resets_at: window
                .reset_at
                .filter(|&at| at > 0)
                .or(window.reset_after_seconds.map(|left| now + left)),
        })
    };
    let mut all: Vec<_> = [limit.primary_window, limit.secondary_window]
        .into_iter()
        .flatten()
        .filter_map(known)
        .collect();
    all.sort_by_key(|window| window.seconds);
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::serve_http;
    use serde_json::{Value, json};
    use tokio::net::TcpListener;

    const NOW: i64 = 1_800_000_000;

    fn parsed(body: Value) -> Vec<LimitWindow> {
        windows(serde_json::from_value(body).unwrap(), NOW)
    }

    fn window(seconds: u64, used: f64, resets_at: Option<i64>) -> LimitWindow {
        LimitWindow {
            seconds,
            used,
            resets_at,
        }
    }

    #[test]
    fn plus_has_five_hours_and_a_week_shortest_first() {
        let body = json!({"plan_type": "plus", "rate_limit": {
            "primary_window": {"used_percent": 88, "limit_window_seconds": 604_800, "reset_at": NOW + 9},
            "secondary_window": {"used_percent": 36.5, "limit_window_seconds": 18_000, "reset_at": NOW + 5},
        }});
        let expected = [
            window(18_000, 36.5, Some(NOW + 5)),
            window(604_800, 88.0, Some(NOW + 9)),
        ];
        assert_eq!(parsed(body), expected);
    }

    #[test]
    fn pro_has_only_a_week() {
        let body = json!({"plan_type": "pro", "rate_limit": {
            "allowed": true,
            "primary_window": {"used_percent": 18, "limit_window_seconds": 604_800, "reset_at": NOW + 9,
                "reset_after_seconds": 9},
            "secondary_window": null,
        }, "credits": {"has_credits": false}});
        assert_eq!(parsed(body), [window(604_800, 18.0, Some(NOW + 9))]);
    }

    #[test]
    fn a_reset_may_be_told_as_time_left_or_not_at_all() {
        let one = |extra: Value| {
            let mut only = json!({"used_percent": 1, "limit_window_seconds": 60});
            only.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            parsed(json!({"rate_limit": {"primary_window": only}}))[0].resets_at
        };
        assert_eq!(one(json!({"reset_after_seconds": 600})), Some(NOW + 600));
        assert_eq!(
            one(json!({"reset_at": 0, "reset_after_seconds": 5})),
            Some(NOW + 5)
        );
        assert_eq!(one(json!({})), None);
    }

    #[test]
    fn percent_stays_in_range_and_a_window_without_a_length_is_dropped() {
        let body = json!({"rate_limit": {
            "primary_window": {"used_percent": 130, "limit_window_seconds": 18_000},
            "secondary_window": {"used_percent": 5, "limit_window_seconds": 0},
        }});
        assert_eq!(parsed(body), [window(18_000, 100.0, None)]);
        let body = json!({"rate_limit": {"primary_window": {"used_percent": 5}}});
        assert_eq!(parsed(body), []);
    }

    #[test]
    fn an_account_without_limits_has_no_windows() {
        assert_eq!(
            parsed(json!({"plan_type": "enterprise", "rate_limit": null})),
            []
        );
        assert_eq!(parsed(json!({})), []);
    }

    /// Reads from a service that always answers alike. Also gives what it was asked.
    async fn ask(status: &'static str, body: &str) -> (Result<Vec<LimitWindow>>, Vec<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/usage", listener.local_addr().unwrap());
        let heads = serve_http(listener, status, body.into());
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("auth.json");
        let stored =
            json!({"access_token": "secret", "account_id": "acc", "expires_at": i64::MAX / 2});
        std::fs::write(&file, stored.to_string()).unwrap();
        let answer = read_from(&url, &file, "http://127.0.0.1:1/unused").await;
        let asked = heads.lock().unwrap().iter().map(|r| r.0.clone()).collect();
        (answer, asked)
    }

    #[tokio::test]
    async fn asks_once_and_reads_the_answer() {
        let body = json!({"rate_limit": {"primary_window":
            {"used_percent": 18, "limit_window_seconds": 604_800, "reset_at": NOW}}});
        let (answer, asked) = ask("200 OK", &body.to_string()).await;
        assert_eq!(answer.unwrap(), [window(604_800, 18.0, Some(NOW))]);
        assert_eq!(asked, ["GET /usage HTTP/1.1"]);
    }

    #[tokio::test]
    async fn a_refusal_a_redirect_and_nonsense_are_errors_without_secrets() {
        for (status, body) in [
            ("401 Unauthorized", "{}"),
            ("302 Found\r\nLocation: /elsewhere", ""),
            ("500 Oops", ""),
            ("200 OK", "<html>"),
            ("", ""),
        ] {
            let (answer, asked) = ask(status, body).await;
            let error = format!("{:#}", answer.unwrap_err());
            assert!(!error.contains("secret"), "{error}");
            assert_eq!(asked.len(), 1, "{status} must not be repeated or followed");
        }
    }

    #[tokio::test]
    async fn signed_out_asks_nobody() {
        let missing = Path::new("/nonexistent/auth.json");
        let error = read_from("http://127.0.0.1:1/", missing, "http://127.0.0.1:1/").await;
        assert!(error.unwrap_err().to_string().contains("sign in"));
    }
}
