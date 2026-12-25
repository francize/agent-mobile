//! The only way for a text of the agent into a command line of the phone.

use crate::apps::AppsError;

/// One word for the shell, whatever it holds. A zero byte would cut the command there.
pub fn quote(text: &str) -> Result<String, AppsError> {
    if text.contains('\0') {
        return Err(AppsError::Refused("a text cannot hold a zero byte".into()));
    }
    Ok(format!("'{}'", text.replace('\'', r"'\''")))
}

/// The same for the id of an app. What Android does not take as an id is not on the phone.
pub fn package(id: &str) -> Result<String, AppsError> {
    if id.len() > 255 || !id.split('.').all(is_part) {
        return Err(AppsError::NoSuchApp);
    }
    quote(id)
}

fn is_part(part: &str) -> bool {
    part.starts_with(|first: char| first.is_ascii_alphabetic())
        && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Through a real shell and back.
    #[cfg(unix)]
    fn spoken(text: &str) -> Vec<u8> {
        let command = format!("printf %s {}", quote(text).unwrap());
        let output = std::process::Command::new("/bin/sh")
            .args(["-c", &command])
            .output()
            .unwrap();
        assert!(output.status.success() && output.stderr.is_empty());
        output.stdout
    }

    #[cfg(unix)]
    #[test]
    fn a_shell_reads_every_text_as_one_word() {
        for text in [
            "",
            " ",
            "plain",
            "it's",
            "'",
            "''\\''",
            "\\",
            "\\'",
            "say \"hi\"",
            "one\ntwo\r\n\tthree",
            "$(touch /tmp/agent-mobile-was-here)",
            "`id`",
            "$HOME ${HOME} $$ $?",
            "a; id; b",
            "a && id || id | id &",
            "> /dev/null < /dev/zero",
            "-rf",
            "--user 10",
            "* ? [a-z] ~ {a,b}",
            "#comment",
            "!!",
            "你好，世界 👋 é\u{301}\u{202e}",
        ] {
            assert_eq!(spoken(text), text.as_bytes(), "{text:?}");
        }
    }

    #[test]
    fn a_zero_byte_is_refused() {
        assert!(matches!(quote("a\0b"), Err(AppsError::Refused(_))));
    }

    #[test]
    fn only_ids_that_android_knows_are_taken() {
        for id in [
            "android",
            "com.example.notes",
            "a.B2_c",
            "com.example.App_1",
        ] {
            assert_eq!(package(id), Ok(format!("'{id}'")));
        }
        let long = "a".repeat(256);
        for id in [
            "",
            ".",
            "com..example",
            "com.example.",
            ".com",
            "com.1example",
            "com._example",
            "com.example;id",
            "com.example id",
            "com.example\n",
            "$(id)",
            "`id`",
            "-n",
            "--user",
            "com.example/.Main",
            "com.example'",
            "com.exämple",
            "com-example",
            &long,
        ] {
            assert_eq!(package(id), Err(AppsError::NoSuchApp), "{id:?}");
        }
    }
}
