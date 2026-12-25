//! What a crash report of an iPhone says. An `.ips` file is one line of JSON about the report,
//! then the report itself, also JSON.

use serde_json::Value;

/// An endless recursion leaves hundreds of equal calls.
const MAX_CALLS: usize = 64;
const MAX_REASON: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrashReport {
    pub bundle_id: String,
    /// In the time zone of the phone.
    pub time: String,
    pub reason: String,
    /// Of the thread that failed, outermost call last.
    pub stack: Vec<String>,
}

/// `None` for a file that is cut off or about something else, such as an app that used too much
/// of the processor.
pub fn parse_crash_report(text: &str) -> Option<CrashReport> {
    let (head, body) = text.split_once('\n')?;
    let head: Value = serde_json::from_str(head).ok()?;
    let body: Value = serde_json::from_str(body).ok()?;
    let bundle_id =
        string(&head["bundleID"]).or_else(|| string(&body["bundleInfo"]["CFBundleIdentifier"]))?;
    let time = string(&body["captureTime"]).or_else(|| string(&head["timestamp"]))?;
    Some(CrashReport {
        bundle_id: bundle_id.into(),
        time: time.into(),
        reason: reason(&body)?,
        stack: stack(&body),
    })
}

/// Whether the end of this report is missing, and it is of this app or does not say whose it is.
pub fn is_cut_off(text: &str, bundle_id: &str) -> bool {
    let (head, body) = text.split_once('\n').unwrap_or((text, ""));
    let head: Value = match serde_json::from_str(head) {
        Ok(head) => head,
        Err(error) => return error.is_eof(),
    };
    let ends = serde_json::from_str::<Value>(body).is_err_and(|error| error.is_eof());
    ends && string(&head["bundleID"]).is_none_or(|id| id == bundle_id)
}

/// What the app itself said comes first. The signal alone explains little.
fn reason(body: &Value) -> Option<String> {
    let mut parts = Vec::new();
    parts.extend(thrown(&body["exceptionReason"]));
    parts.extend(said(&body["asi"]));
    parts.extend(ended_by(&body["termination"]));
    parts.extend(signal(&body["exception"]));
    if parts.is_empty() {
        return None;
    }
    Some(shortened(&parts.join("; "), MAX_REASON))
}

fn thrown(exception: &Value) -> Option<String> {
    let message = string(&exception["composed_message"])?;
    let name = string(&exception["name"]).unwrap_or("exception");
    Some(format!("{name}: {message}"))
}

/// Last words, by library. `fatalError` of Swift is one of them.
fn said(words: &Value) -> Vec<String> {
    let libraries = words.as_object().into_iter().flatten();
    let lines = libraries.flat_map(|(_, lines)| lines.as_array().into_iter().flatten());
    let lines = lines.filter_map(Value::as_str).map(str::trim);
    lines
        .filter(|line| !line.is_empty() && *line != "abort() called")
        .map(str::to_owned)
        .collect()
}

/// Who ended it, unless that was a mere signal. The system does it to an app that hangs.
fn ended_by(termination: &Value) -> Option<String> {
    let namespace = string(&termination["namespace"]).filter(|name| *name != "SIGNAL")?;
    let code = termination["code"].as_u64().unwrap_or(0);
    let mut text = format!("ended by {namespace}, code {code:#x}");
    let details = [
        &termination["indicator"],
        &termination["reasons"],
        &termination["details"],
    ];
    for detail in details {
        let lines = detail.as_array().into_iter().flatten().chain([detail]);
        for line in lines.filter_map(Value::as_str) {
            text.push_str(": ");
            text.push_str(line);
        }
    }
    Some(text)
}

fn signal(exception: &Value) -> Option<String> {
    let kind = string(&exception["type"])?;
    let mut text = kind.to_owned();
    if let Some(signal) = string(&exception["signal"]) {
        text.push_str(&format!(" ({signal})"));
    }
    if let Some(detail) = string(&exception["subtype"]) {
        text.push_str(&format!(" {detail}"));
    }
    Some(text)
}

/// After an exception the thread itself only shows how the app was ended. Where it was thrown
/// is kept apart.
fn stack(body: &Value) -> Vec<String> {
    let thrown_at = body["lastExceptionBacktrace"].as_array();
    let calls = thrown_at.or_else(|| failed_thread(body)?["frames"].as_array());
    let calls = calls.map(Vec::as_slice).unwrap_or_default();
    let mut lines: Vec<String> = calls
        .iter()
        .take(MAX_CALLS)
        .map(|call| describe(call, &body["usedImages"]))
        .collect();
    if calls.len() > MAX_CALLS {
        lines.push(format!("... {} more", calls.len() - MAX_CALLS));
    }
    lines
}

fn failed_thread(body: &Value) -> Option<&Value> {
    let threads = body["threads"].as_array()?;
    let numbered = body["faultingThread"]
        .as_u64()
        .and_then(|number| threads.get(usize::try_from(number).ok()?));
    numbered.or_else(|| {
        let mut threads = threads.iter();
        threads.find(|thread| thread["triggered"].as_bool() == Some(true))
    })
}

/// A call without a name gets what `atos` needs to find it: its address and that of the image.
fn describe(call: &Value, images: &Value) -> String {
    let image = &images[call["imageIndex"].as_u64().unwrap_or(u64::MAX) as usize];
    let name = string(&image["name"]).unwrap_or("???");
    let offset = call["imageOffset"].as_u64().unwrap_or(0);
    let Some(symbol) = string(&call["symbol"]) else {
        let base = image["base"].as_u64().unwrap_or(0);
        let address = base.wrapping_add(offset);
        return format!("{name} {address:#x} ({base:#x} + {offset})");
    };
    let within = call["symbolLocation"].as_u64().unwrap_or(0);
    let file = string(&call["sourceFile"]);
    match (file, call["sourceLine"].as_u64()) {
        (Some(file), Some(line)) => format!("{name} {symbol} ({file}:{line})"),
        _ => format!("{name} {symbol} + {within}"),
    }
}

fn string(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

fn shortened(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text.to_owned(),
    }
}

#[cfg(test)]
#[path = "ios_crash_tests.rs"]
mod tests;
