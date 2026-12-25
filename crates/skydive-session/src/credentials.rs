//! The stored ChatGPT sign-in. The sky4iphone command line tool reads and writes the same file.
use anyhow::{Context, Result, anyhow};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    fmt, fs,
    io::{ErrorKind, Write},
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tempfile::NamedTempFile;

/// A token this close to its end is renewed first.
const EXPIRY_MARGIN: i64 = 60;
/// For a token that does not say how long it lives.
const DEFAULT_LIFETIME: i64 = 3600;
/// Windows cannot replace a file while another program, such as a virus scanner, reads it. That
/// takes a moment, and a lost refresh token means signing in again.
const TRIES: u32 = if cfg!(windows) { 20 } else { 1 };
const PAUSE: Duration = Duration::from_millis(25);

#[derive(Clone, PartialEq, Serialize)]
pub(crate) struct Credentials {
    pub access_token: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    pub account_id: String,
    /// Unix time. 0 when unknown.
    pub expires_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
}

/// Without the tokens, so that no log can hold them.
impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

/// What the token service answers.
#[derive(Deserialize)]
pub(crate) struct Grant {
    access_token: String,
    refresh_token: Option<String>,
    id_token: Option<String>,
    /// Seconds from now.
    expires_in: Option<i64>,
}

/// What a token says about its owner. The signature is not checked: this is for display, for the
/// account header and to renew in time. The service judges the token itself.
#[derive(Default)]
struct Claims {
    account_id: Option<String>,
    plan: Option<String>,
    email: Option<String>,
    expires_at: Option<i64>,
}

impl Claims {
    /// Empty for anything that is not a JWT.
    fn of(token: &str) -> Self {
        let payload = || {
            let mut parts = token.split('.');
            let (_, payload, _) = (parts.next()?, parts.next()?, parts.next()?);
            let json = URL_SAFE_NO_PAD.decode(payload.trim_end_matches('=')).ok()?;
            serde_json::from_slice(&json).ok()
        };
        let payload: Value = payload().unwrap_or_default();
        let account = &payload["https://api.openai.com/auth"];
        Self {
            account_id: text(account, "chatgpt_account_id"),
            plan: text(account, "chatgpt_plan_type"),
            email: text(&payload, "email"),
            expires_at: payload["exp"].as_i64(),
        }
    }
}

/// A field that is a string with something in it.
fn text(object: &Value, field: &str) -> Option<String> {
    let text = object.get(field)?.as_str()?;
    (!text.is_empty()).then(|| text.to_owned())
}

pub(crate) fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.unwrap_or_default().as_secs() as i64
}

impl Credentials {
    /// None when nobody is signed in, or when the file is of no use.
    pub fn load(file: &Path) -> Option<Self> {
        Self::read(&serde_json::from_slice(&fs::read(file).ok()?).ok()?)
    }

    /// Takes our own flat layout, and the one of the Codex command line tool, which keeps the
    /// tokens one level down. What is missing may be in the tokens themselves.
    fn read(file: &Value) -> Option<Self> {
        let tokens = file.get("tokens").unwrap_or(file);
        let access_token = text(tokens, "access_token")?;
        let access = Claims::of(&access_token);
        let id = Claims::of(&text(tokens, "id_token").unwrap_or_default());
        let expires_at = tokens["expires_at"].as_i64();
        Some(Self {
            refresh_token: text(tokens, "refresh_token"),
            account_id: text(tokens, "account_id")
                .or(access.account_id)
                .or(id.account_id)?,
            expires_at: expires_at
                .or(access.expires_at)
                .or(id.expires_at)
                .unwrap_or(0),
            plan_type: text(tokens, "plan_type").or(access.plan).or(id.plan),
            email: text(tokens, "email")
                .or_else(|| text(file, "email"))
                .or(id.email)
                .or(access.email),
            access_token,
        })
    }

    /// `previous` fills in what a renewal does not repeat. None without a token or an account.
    pub fn granted(grant: Grant, previous: Option<&Self>, now: i64) -> Option<Self> {
        let access = Claims::of(&grant.access_token);
        let id = Claims::of(&grant.id_token.unwrap_or_default());
        let kept = previous.cloned();
        let kept = kept.as_ref();
        Some(Self {
            refresh_token: grant
                .refresh_token
                .filter(|token| !token.is_empty())
                .or_else(|| kept?.refresh_token.clone()),
            account_id: access
                .account_id
                .or(id.account_id)
                .or_else(|| Some(kept?.account_id.clone()))?,
            expires_at: grant
                .expires_in
                .map(|seconds| now.saturating_add(seconds))
                .or(access.expires_at)
                .or(id.expires_at)
                .unwrap_or(now + DEFAULT_LIFETIME),
            plan_type: access.plan.or(id.plan).or_else(|| kept?.plan_type.clone()),
            email: id.email.or(access.email).or_else(|| kept?.email.clone()),
            access_token: Some(grant.access_token).filter(|token| !token.is_empty())?,
        })
    }

    /// An unknown end is not expired: the service will say so.
    pub fn is_expired(&self, now: i64) -> bool {
        self.expires_at > 0 && now >= self.expires_at - EXPIRY_MARGIN
    }

    /// Readers see the old file or the new one, never a part. Only the owner can read it, and
    /// only the owner can open its directory.
    pub fn save(&self, file: &Path) -> Result<()> {
        // The cause would name the home directory, and logs end up in public issues.
        self.write(file)
            .map_err(|_| anyhow!("could not save the sign-in"))
    }

    fn write(&self, file: &Path) -> Result<()> {
        let directory = file.parent().context("a file needs a directory")?;
        fs::create_dir_all(directory)?;
        // On Windows the profile folder already lets in only its owner and administrators.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(directory, fs::Permissions::from_mode(0o700));
        }
        // Created with mode 0600.
        let mut new = NamedTempFile::new_in(directory)?;
        serde_json::to_writer_pretty(&mut new, self)?;
        new.write_all(b"\n")?;
        new.as_file().sync_all()?;
        replace(new, file)
    }
}

/// The old file stays if this fails.
fn replace(mut new: NamedTempFile, file: &Path) -> Result<()> {
    for tries_left in (0..TRIES).rev() {
        match new.persist(file) {
            Ok(_) => break,
            Err(failed) if tries_left == 0 => return Err(failed.error.into()),
            Err(failed) => new = failed.file,
        }
        std::thread::sleep(PAUSE);
    }
    Ok(())
}

/// Already gone is fine.
pub(crate) fn delete(file: &Path) -> Result<()> {
    match fs::remove_file(file) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e).context("could not delete the sign-in"),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_800_000_000;

    fn token(payload: Value) -> String {
        format!("e30.{}.x", URL_SAFE_NO_PAD.encode(payload.to_string()))
    }

    fn owner(account: &str, plan: &str) -> Value {
        json!({"chatgpt_account_id": account, "chatgpt_plan_type": plan})
    }

    fn access() -> String {
        token(json!({"exp": 7, "https://api.openai.com/auth": owner("from-access", "plus")}))
    }

    fn id() -> String {
        token(json!({"exp": 8, "email": "id@example.com",
            "https://api.openai.com/auth": owner("from-id", "free")}))
    }

    fn stored() -> Credentials {
        Credentials {
            access_token: "old".into(),
            refresh_token: Some("first".into()),
            account_id: "stored".into(),
            expires_at: 5,
            plan_type: Some("pro".into()),
            email: Some("stored@example.com".into()),
        }
    }

    #[test]
    fn a_saved_file_reads_back_and_keeps_its_field_names() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("new/auth.json");
        stored().save(&file).unwrap();
        assert_eq!(Credentials::load(&file), Some(stored()));
        let raw: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        let expected = json!({"access_token": "old", "refresh_token": "first",
            "account_id": "stored", "expires_at": 5, "plan_type": "pro",
            "email": "stored@example.com"});
        assert_eq!(raw, expected);

        let bare = Credentials {
            refresh_token: None,
            plan_type: None,
            email: None,
            ..stored()
        };
        bare.save(&file).unwrap();
        let raw: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        let expected = json!({"access_token": "old", "account_id": "stored", "expires_at": 5});
        assert_eq!(raw, expected);
    }

    #[cfg(unix)]
    #[test]
    fn only_the_owner_can_read_it_and_nothing_else_is_left_behind() {
        use std::{fs::Permissions, os::unix::fs::PermissionsExt};
        let directory = tempfile::tempdir().unwrap();
        let home = directory.path().join("home");
        fs::create_dir(&home).unwrap();
        fs::set_permissions(&home, Permissions::from_mode(0o755)).unwrap();
        let file = home.join("auth.json");
        fs::write(&file, "old and open").unwrap();
        stored().save(&file).unwrap();
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&home), mode(&file)), (0o700, 0o600));
        assert_eq!(fs::read_dir(&home).unwrap().count(), 1);
    }

    /// As a program does that did not think of others.
    #[cfg(windows)]
    fn read_alone(file: &Path) -> fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        let mut options = fs::File::options();
        options.read(true).share_mode(FILE_SHARE_READ);
        options.open(file).unwrap()
    }

    #[cfg(windows)]
    #[test]
    fn a_program_that_reads_the_old_file_only_delays_a_save() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("auth.json");
        fs::write(&file, "old").unwrap();
        let reader = read_alone(&file);
        let done = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            drop(reader);
        });
        stored().save(&file).unwrap();
        done.join().unwrap();
        assert_eq!(Credentials::load(&file), Some(stored()));
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn a_save_gives_up_on_a_file_that_stays_open_and_keeps_it() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("auth.json");
        fs::write(&file, "old").unwrap();
        let reader = read_alone(&file);
        assert!(stored().save(&file).is_err());
        drop(reader);
        assert_eq!(fs::read_to_string(&file).unwrap(), "old");
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_save_that_fails_leaves_nothing_and_names_no_path() {
        let directory = tempfile::tempdir().unwrap();
        // A directory in the place of the file cannot be replaced.
        let file = directory.path().join("auth.json");
        fs::create_dir(&file).unwrap();
        let error = format!("{:#}", stored().save(&file).unwrap_err());
        assert_eq!(error, "could not save the sign-in");
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn the_layout_of_codex_is_read_too() {
        let file = json!({"OPENAI_API_KEY": null, "last_refresh": "2026-01-01T00:00:00Z",
            "account_id": "ignored", "tokens": {"access_token": access(), "id_token": id(),
            "refresh_token": "r", "account_id": "nested"}});
        let read = Credentials::read(&file).unwrap();
        assert_eq!(read.account_id, "nested");
        assert_eq!(read.refresh_token.as_deref(), Some("r"));
        assert_eq!(read.expires_at, 7);
        assert_eq!(read.plan_type.as_deref(), Some("plus"));
        assert_eq!(read.email.as_deref(), Some("id@example.com"));
    }

    #[test]
    fn missing_fields_come_from_the_tokens() {
        let read = |file: Value| Credentials::read(&file);
        let from_access = read(json!({"access_token": access(), "refresh_token": ""})).unwrap();
        assert_eq!(from_access.account_id, "from-access");
        assert_eq!(from_access.refresh_token, None);
        let from_id = read(json!({"access_token": "opaque", "id_token": id()})).unwrap();
        assert_eq!(from_id.account_id, "from-id");
        assert_eq!(from_id.expires_at, 8);
        // The wrong type counts as missing.
        let odd = json!({"access_token": access(), "account_id": 5, "expires_at": "soon"});
        assert_eq!(read(odd).unwrap().account_id, "from-access");
        let unknown = read(json!({"access_token": "opaque", "account_id": "a"})).unwrap();
        assert_eq!((unknown.expires_at, unknown.is_expired(NOW)), (0, false));
    }

    #[test]
    fn a_useless_file_is_signed_out() {
        for file in [
            json!({}),
            json!([]),
            json!("text"),
            json!({"access_token": "", "account_id": "a"}),
            json!({"access_token": "no account"}),
            json!({"access_token": "a", "account_id": "a", "tokens": null}),
        ] {
            assert_eq!(Credentials::read(&file), None, "{file}");
        }
    }

    #[test]
    fn padded_and_broken_tokens_are_survived() {
        let payload = json!({"email": "a@b.example"}).to_string();
        let padded = base64::engine::general_purpose::URL_SAFE.encode(payload);
        let email = |token: &str| Claims::of(token).email;
        assert_eq!(
            email(&format!("e30.{padded}.x")).as_deref(),
            Some("a@b.example")
        );
        for broken in ["", "word", "a.b", "a.%%%.c", "a.e30.c", "e30.W10.x"] {
            assert_eq!(email(broken), None, "{broken}");
        }
    }

    fn grant(value: Value) -> Grant {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_first_grant_describes_the_account() {
        let full = grant(json!({"access_token": access(), "refresh_token": "r",
            "id_token": id(), "expires_in": 100, "scope": "ignored"}));
        let new = Credentials::granted(full, None, NOW).unwrap();
        assert_eq!(new.account_id, "from-access");
        assert_eq!(new.plan_type.as_deref(), Some("plus"));
        assert_eq!(new.email.as_deref(), Some("id@example.com"));
        assert_eq!(new.expires_at, NOW + 100);

        let opaque = json!({"access_token": "opaque", "id_token": id()});
        let new = Credentials::granted(grant(opaque), None, NOW).unwrap();
        assert_eq!((new.account_id.as_str(), new.expires_at), ("from-id", 8));
        for useless in [
            json!({"access_token": "opaque"}),
            json!({"access_token": "", "id_token": id()}),
        ] {
            assert_eq!(Credentials::granted(grant(useless), None, NOW), None);
        }
    }

    #[test]
    fn a_renewal_keeps_what_the_answer_leaves_out() {
        let bare = grant(json!({"access_token": "new", "refresh_token": null}));
        let new = Credentials::granted(bare, Some(&stored()), NOW).unwrap();
        let expected = Credentials {
            access_token: "new".into(),
            expires_at: NOW + DEFAULT_LIFETIME,
            ..stored()
        };
        assert_eq!(new, expected);
        let rotated = grant(json!({"access_token": "new", "refresh_token": "second"}));
        let new = Credentials::granted(rotated, Some(&stored()), NOW).unwrap();
        assert_eq!(new.refresh_token.as_deref(), Some("second"));
    }

    #[test]
    fn a_token_expires_a_minute_early() {
        let until = |expires_at| Credentials {
            expires_at,
            ..stored()
        };
        assert!(!until(NOW + 61).is_expired(NOW));
        assert!(until(NOW + 60).is_expired(NOW));
        assert!(until(1).is_expired(NOW));
        assert!(!until(i64::MAX).is_expired(NOW));
        assert!(!until(0).is_expired(NOW) && !until(i64::MIN).is_expired(NOW));
    }

    #[test]
    fn deleting_twice_is_fine_and_secrets_stay_out_of_logs() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("auth.json");
        stored().save(&file).unwrap();
        delete(&file).unwrap();
        delete(&file).unwrap();
        assert!(delete(directory.path()).is_err());
        let shown = format!("{:?}", stored());
        assert!(!shown.contains("old") && !shown.contains("first"));
    }
}
