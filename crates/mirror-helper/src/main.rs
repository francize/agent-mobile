//! Sidecar of the AgentMobile app. docs/protocol.md describes its stdio.

mod agent;
mod app;
mod backend;
mod control;
mod door;
mod login;
mod phone;
mod phone_video;
mod protocol;
#[cfg(test)]
mod protocol_samples;
mod reader;
mod screen;
mod skydive;
mod video;
mod writer;

use std::process::exit;
use std::time::Duration;

use backend::Backend;
use mirror_input::SimOptions;
use tracing_subscriber::EnvFilter;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const USAGE: &str = "usage: mirror-helper [--simulate | probe | picture [--swipe] <new folder> [seconds] | --version]";
const PICTURE_SECONDS: &str = "20";
/// The first touch of an iPhone overflows the usual 2 MB in a build without optimization.
const STACK: usize = 8 << 20;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [] => run(app::serve(Backend::live())),
        ["--simulate"] => run(app::serve(Backend::simulating(sim_options()))),
        ["probe"] => run(probe()),
        ["picture", "--swipe", folder] => run(picture(folder, PICTURE_SECONDS, true)),
        ["picture", "--swipe", folder, seconds] => run(picture(folder, seconds, true)),
        ["picture", folder] => run(picture(folder, PICTURE_SECONDS, false)),
        ["picture", folder, seconds] => run(picture(folder, seconds, false)),
        ["--version"] => println!("mirror-helper {VERSION}"),
        _ => {
            eprintln!("{USAGE}");
            exit(2);
        }
    }
}

/// Tests say here what the simulated phone is and what goes wrong with it.
fn sim_options() -> SimOptions {
    let words = std::env::var_os("AGENT_MOBILE_SIM").unwrap_or_default();
    words.to_string_lossy().parse().unwrap_or_else(|error| {
        eprintln!("AGENT_MOBILE_SIM: {error}");
        exit(2);
    })
}

fn run(work: impl Future<Output = i32>) -> ! {
    // A release build ends at a panic. Cargo ignores that setting for tests, which would then miss one.
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        report(panic);
        std::process::abort();
    }));
    let filter = log_filter(std::env::var("RUST_LOG").ok().as_deref());
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::new(filter))
        .with_writer(std::io::stderr)
        .with_ansi(false)
        // It would report a broken stderr on stderr, and that panics. After the app was killed this
        // must not keep the helper from lifting the finger.
        .log_internal_errors(false)
        .init();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_stack_size(STACK)
        .build()
        .expect("tokio runtime");
    let code = runtime.block_on(work);
    // Without waiting for the stdin thread, which may still sit in a read.
    exit(code)
}

/// What the connected phones offer, for a person at a terminal. Changes nothing on them.
async fn probe() -> i32 {
    match mirror_input::probe_report().await {
        Ok(report) => {
            print!("{report}");
            0
        }
        Err(error) => {
            eprintln!("{error:#}");
            1
        }
    }
}

/// Records what an iPhone on iOS 27 shows, for a person at a terminal. The phone's camera is black meanwhile.
async fn picture(folder: &str, seconds: &str, swipe: bool) -> i32 {
    let Ok(seconds @ 1..=600) = seconds.parse() else {
        eprintln!("seconds: 1 to 600");
        return 2;
    };
    eprintln!("Recording for {seconds} seconds. The iPhone has to be unlocked.");
    let length = Duration::from_secs(seconds);
    match mirror_input::record_picture(folder.as_ref(), length, swipe, app::stop_signal()).await {
        Ok(report) => {
            print!("{report}");
            0
        }
        Err(error) => {
            eprintln!("{error:#}");
            1
        }
    }
}

/// idevice logs payloads below `warn`, so it stays quiet unless RUST_LOG names it.
/// webrtc warns about every network interface, addresses included.
fn log_filter(rust_log: Option<&str>) -> String {
    match rust_log.filter(|v| !v.is_empty()) {
        None => "warn,idevice=warn,webrtc=error".into(),
        Some(v) if v.contains("idevice") => v.into(),
        Some(v) => format!("{v},idevice=warn"),
    }
}

#[cfg(test)]
mod tests {
    use super::log_filter;

    #[test]
    fn idevice_stays_at_warn_unless_named() {
        assert_eq!(log_filter(None), "warn,idevice=warn,webrtc=error");
        assert_eq!(log_filter(Some("")), "warn,idevice=warn,webrtc=error");
        assert_eq!(log_filter(Some("debug")), "debug,idevice=warn");
        assert_eq!(log_filter(Some("idevice=trace")), "idevice=trace");
    }
}
