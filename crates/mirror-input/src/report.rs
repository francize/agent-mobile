//! The text behind `mirror-helper probe`. Reads only: no pairing, no mounting, no touch.

use std::fmt::Write;
use std::time::Duration;

use idevice::usbmuxd::UsbmuxdDevice;
use tokio::time::timeout;

use crate::tunnel::{
    DeveloperImage, MounterState, TOUCH_SERVICES, open_tunnel, provider, read_mounter, usb_devices,
};
use crate::types::{DeviceSummary, Trust};
use crate::watch::describe;

const USBMUXD: Duration = Duration::from_secs(5);

/// Name and full UDID are left out, because people paste this into bug reports.
pub async fn probe_report() -> anyhow::Result<String> {
    let devices = timeout(USBMUXD, usb_devices()).await??;
    if devices.is_empty() {
        return Ok("No iPhone on USB.\n".into());
    }
    let mut report = String::new();
    for device in devices {
        report.push_str(&render(&inspect(device).await));
    }
    Ok(report)
}

struct Findings {
    summary: DeviceSummary,
    mounter: MounterState,
    /// Names the phone offers over the tunnel, or why there is none.
    services: Result<Vec<String>, String>,
}

async fn inspect(device: UsbmuxdDevice) -> Findings {
    let provider = provider(&device);
    let summary = describe(device).await;
    if summary.trust != Trust::Trusted {
        let services = Err("needs a trusted phone".into());
        return Findings {
            summary,
            mounter: MounterState::default(),
            services,
        };
    }
    let mounter = read_mounter(&provider).await;
    let services = match open_tunnel(&provider).await {
        Ok((_adapter, handshake)) => Ok(handshake.services.into_keys().collect()),
        Err(failure) => Err(failure.detail),
    };
    Findings {
        summary,
        mounter,
        services,
    }
}

fn render(findings: &Findings) -> String {
    let Findings {
        summary,
        mounter,
        services,
    } = findings;
    let developer_mode = match mounter.developer_mode {
        Some(true) => "on",
        Some(false) => "off",
        None => "unknown",
    };
    let image = match &mounter.image {
        Some(DeveloperImage::Absent) => "not mounted",
        Some(DeveloperImage::Mounted { build }) => build.as_deref().unwrap_or("mounted"),
        None => "unknown",
    };
    let mut text = String::new();
    let mut line = |label: &str, value: &str| {
        let _ = writeln!(text, "  {label:<16}{value}");
    };
    line("device", &masked(&summary.id));
    line("product", &summary.product_type);
    line(
        "iOS",
        &format!("{} ({:?})", summary.os_version, summary.support),
    );
    line("trust", &format!("{:?}", summary.trust));
    line("developer mode", developer_mode);
    line("developer image", image);
    match services {
        Ok(names) => {
            line("tunnel", &format!("{} services", names.len()));
            let instruments = names
                .iter()
                .any(|name| name == crate::iphone_picture::INSTRUMENTS);
            line(
                "Instruments",
                if instruments { "found" } else { "unavailable" },
            );
            for name in TOUCH_SERVICES {
                let found = names.iter().any(|offered| offered == name);
                line(
                    "",
                    &format!("{} {name}", if found { "found  " } else { "MISSING" }),
                );
            }
        }
        Err(reason) => line("tunnel", reason),
    }
    format!("{}\n{text}", summary.model)
}

fn masked(udid: &str) -> String {
    let start = udid
        .char_indices()
        .rev()
        .nth(3)
        .map_or(0, |(index, _)| index);
    format!("...{}", &udid[start..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Platform, Support};

    fn findings(services: Result<Vec<String>, String>) -> Findings {
        Findings {
            summary: DeviceSummary {
                id: "00000000-SECRETPART-1234".into(),
                platform: Platform::Ios,
                name: "Somebody's phone".into(),
                model: "iPhone 14 Plus".into(),
                product_type: "iPhone14,8".into(),
                os_version: "27.3".into(),
                support: Support::Supported,
                trust: Trust::Trusted,
            },
            mounter: MounterState {
                developer_mode: Some(true),
                image: Some(DeveloperImage::Mounted {
                    build: Some("27X1".into()),
                }),
            },
            services,
        }
    }

    #[test]
    fn shows_what_touch_control_needs() {
        let text = render(&findings(Ok(vec![TOUCH_SERVICES[0].into()])));
        for part in [
            "iPhone 14 Plus",
            "27.3",
            "Trusted",
            "27X1",
            "1 services",
            "found  ",
        ] {
            assert!(text.contains(part), "{part} missing in {text}");
        }
        assert_eq!(text.matches("MISSING").count(), 2);
    }

    #[test]
    fn reports_the_screenshot_transport_separately() {
        let name = crate::iphone_picture::INSTRUMENTS;
        let present = render(&findings(Ok(vec![name.into()])));
        assert!(
            present
                .lines()
                .any(|line| line.contains("Instruments") && line.ends_with("found"))
        );
        assert!(render(&findings(Ok(vec![]))).contains("unavailable"));
    }

    #[test]
    fn hides_the_name_and_most_of_the_udid() {
        let text = render(&findings(Err("tunnel: timed out".into())));
        assert!(text.contains("...1234") && text.contains("tunnel: timed out"));
        assert!(!text.contains("SECRET") && !text.contains("Somebody"));
    }

    #[test]
    fn masks_short_identifiers_without_panicking() {
        assert_eq!(masked("ab"), "...ab");
        assert_eq!(masked(""), "...");
        assert_eq!(masked("abcdef"), "...cdef");
    }
}
