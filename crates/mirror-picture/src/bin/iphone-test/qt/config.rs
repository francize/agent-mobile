//! Parse only configuration and interface descriptors. Never request string descriptors.
use anyhow::{Result, ensure};

#[derive(Debug, PartialEq)]
pub(super) struct Configuration {
    pub value: u8,
    pub video: Option<u8>,
    pub mux: bool,
}

pub(super) fn parse(data: &[u8]) -> Result<Configuration> {
    ensure!(
        data.len() >= 9
            && data[0] == 9
            && data[1] == 2
            && usize::from(u16::from_le_bytes([data[2], data[3]])) == data.len(),
        "Invalid configuration header"
    );
    let mut cfg = Configuration {
        value: data[5],
        video: None,
        mux: false,
    };
    let mut rest = &data[9..];
    while !rest.is_empty() {
        let size = rest[0] as usize;
        ensure!(
            (2..=rest.len()).contains(&size),
            "Invalid USB descriptor length"
        );
        let (item, tail) = rest.split_at(size);
        rest = tail;
        if item[1] != 4 {
            continue;
        }
        ensure!(size >= 9, "Truncated USB interface");
        if item[3] != 0 {
            continue;
        }
        match (item[5], item[6], item[7]) {
            (0xff, 0x2a, _) => cfg.video = Some(item[2]),
            (0xff, 0xfe, 2) => cfg.mux = true,
            _ => {}
        }
    }
    Ok(cfg)
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub(super) struct Pipes {
    pub config: u8,
    pub interface: u8,
    pub input: u8,
    pub output: u8,
}

// Only endpoints of the same default FF/2A alternate setting belong to the stream.
pub(super) fn pipes(data: &[u8]) -> Result<Option<Pipes>> {
    let cfg = parse(data)?;
    let Some(interface) = cfg.video else {
        return Ok(None);
    };
    ensure!(
        cfg.value != 0 && interface >= 2 && cfg.mux,
        "Unsafe video configuration / 视频配置缺少独立控制接口"
    );
    let mut result = Pipes {
        config: cfg.value,
        interface,
        input: 0,
        output: 0,
    };
    let mut selected = false;
    let mut seen = false;
    let mut rest = &data[9..];
    while !rest.is_empty() {
        let (item, tail) = rest.split_at(rest[0] as usize);
        rest = tail;
        match item[1] {
            4 => {
                selected = item[3] == 0 && item[5] == 255 && item[6] == 42;
                if selected {
                    ensure!(!seen, "Ambiguous video interface");
                    seen = true;
                }
            }
            5 if selected => {
                ensure!(item.len() >= 7, "Truncated endpoint");
                if item[3] & 3 != 2 {
                    continue;
                }
                let addr = item[2];
                ensure!(addr & 0x70 == 0 && addr & 15 != 0, "Invalid bulk endpoint");
                let dest = if addr & 128 != 0 {
                    &mut result.input
                } else {
                    &mut result.output
                };
                ensure!(*dest == 0, "Ambiguous bulk endpoint");
                *dest = addr;
            }
            _ => {}
        }
    }
    ensure!(
        result.input != 0 && result.output != 0,
        "Missing video endpoints"
    );
    Ok(Some(result))
}

// Never select an unrelated configuration or claim a video interface
// while the device still reports the original configuration.
#[derive(Debug, PartialEq)]
pub(super) enum OpenStep {
    Wait,
    Claim,
    Select,
}

pub(super) fn open_step(active: u8, original: u8, video: u8, settled: bool) -> OpenStep {
    if active == video && video != 0 && video != original {
        OpenStep::Claim
    } else if active == original && original != 0 && video != 0 && original != video && settled {
        OpenStep::Select
    } else {
        OpenStep::Wait
    }
}

// Select only FF/FE/02 on the active composite configuration. Do not
// infer endpoint numbers from MI_01 or from the video endpoint offsets.
pub(super) fn management(data: &[u8], video: Pipes) -> Result<(Pipes, u16)> {
    ensure!(
        pipes(data)? == Some(video) && video.config == 5 && video.interface == 2,
        "Video configuration changed"
    );
    let mut mux = Pipes {
        config: 5,
        interface: 1,
        input: 0,
        output: 0,
    };
    let mut max_packet = 0;
    let mut selected = false;
    let mut seen = false;
    let mut rest = &data[9..];
    while !rest.is_empty() {
        let (d, tail) = rest.split_at(rest[0] as usize);
        rest = tail;
        match d[1] {
            4 => {
                selected = d[3] == 0 && d[5..8] == [255, 254, 2];
                if selected {
                    ensure!(!seen && d[2] == 1, "Unexpected management interface");
                    seen = true;
                }
            }
            5 if selected => {
                ensure!(d.len() >= 7, "Truncated endpoint");
                if d[3] & 3 != 2 {
                    continue;
                }
                let address = d[2];
                ensure!(
                    address & 0x70 == 0
                        && address & 15 != 0
                        && address != video.input
                        && address != video.output,
                    "Invalid management endpoint"
                );
                if address & 128 == 0 {
                    ensure!(mux.output == 0, "Ambiguous management OUT");
                    max_packet = u16::from_le_bytes([d[4], d[5]]);
                    mux.output = address;
                } else {
                    ensure!(mux.input == 0, "Ambiguous management IN");
                    mux.input = address;
                }
            }
            _ => {}
        }
    }
    ensure!(
        mux.input != 0 && mux.output != 0 && matches!(max_packet, 64 | 512 | 1024),
        "Invalid USBMux pipes"
    );
    Ok((mux, max_packet))
}

// B only. A disappearing device is not proof of recovery and a delayed
// re-enumeration must never result in a second mode request.
#[derive(Default)]
pub(super) struct ParentRestore {
    disabled: bool,
    normal: bool,
}

#[derive(Debug, PartialEq)]
pub(super) enum RestoreStep {
    Wait,
    Disable,
    Ready,
}

impl ParentRestore {
    pub(super) fn observe(&mut self, state: Option<(u8, bool)>) -> RestoreStep {
        let normal = state == Some((3, false));
        let stable = self.normal && normal;
        self.normal = normal;
        if stable {
            RestoreStep::Ready
        } else if !self.disabled && state == Some((5, true)) {
            self.disabled = true;
            RestoreStep::Disable
        } else {
            RestoreStep::Wait
        }
    }
}

// Opt-in port cycling is limited to the tested normal Apple configuration.
pub(super) fn confirmed_empty(mux_count: Option<usize>) -> bool {
    mux_count == Some(0)
}

pub(super) fn can_cycle(active: u8, advertised: bool) -> bool {
    active == 3 && !advertised
}

#[cfg(test)]
mod tests {
    #[test]
    fn parent_restore_waits_for_same_phone_and_disables_only_once() {
        use RestoreStep::*;
        let mut restore = ParentRestore::default();
        assert_eq!(restore.observe(None), Wait);
        assert_eq!(restore.observe(Some((4, true))), Wait);
        assert_eq!(restore.observe(Some((5, true))), Disable);
        assert_eq!(restore.observe(None), Wait);
        assert_eq!(restore.observe(Some((5, true))), Wait);
        assert_eq!(restore.observe(Some((3, false))), Wait);
        assert_eq!(restore.observe(None), Wait);
        assert_eq!(restore.observe(Some((3, false))), Wait);
        assert_eq!(restore.observe(Some((3, false))), Ready);
        let mut natural = ParentRestore::default();
        assert_eq!(natural.observe(Some((3, false))), Wait);
        assert_eq!(natural.observe(Some((3, false))), Ready);
    }

    #[test]
    fn mux_uses_only_distinct_management_pipes() {
        let mut data = vec![
            9, 2, 55, 0, 2, 5, 0, 0, 0, 9, 4, 1, 0, 2, 255, 254, 2, 0, 7, 5, 0x84, 2, 0, 2, 0, 7,
            5, 3, 2, 0, 2, 0, 9, 4, 2, 0, 2, 255, 42, 0, 0, 7, 5, 0x86, 2, 0, 2, 0, 7, 5, 5, 2, 0,
            2, 0,
        ];
        let video = pipes(&data).unwrap().unwrap();
        let (p, size) = management(&data, video).unwrap();
        assert_eq!((p.input, p.output, size), (0x84, 3, 512));
        for (i, b) in [
            (20, 0x86),
            (27, 5),
            (30, 0),
            (11, 0),
            (12, 1),
            (16, 1),
            (5, 3),
            (18, 0),
        ] {
            let original = data[i];
            data[i] = b;
            assert!(management(&data, video).is_err());
            data[i] = original;
        }
    }

    #[test]
    fn no_cycle_when_mux_is_unavailable_or_lists_any_phone() {
        assert!(!super::confirmed_empty(None));
        assert!(!super::confirmed_empty(Some(1)));
        assert!(!super::confirmed_empty(Some(2)));
        assert!(super::confirmed_empty(Some(0)));
    }
    #[test]
    fn no_cycle_during_video_or_on_unknown_config() {
        for active in 0..=u8::MAX {
            assert!(!super::can_cycle(active, true));
            assert_eq!(super::can_cycle(active, false), active == 3);
        }
    }
    use super::*;
    #[test]
    fn wait_for_automatic_selection_and_preserve_unknown_configurations() {
        use OpenStep::*;
        assert_eq!(open_step(3, 3, 5, false), Wait);
        assert_eq!(open_step(5, 3, 5, false), Claim);
        assert_eq!(open_step(5, 3, 5, true), Claim);
        assert_eq!(open_step(3, 3, 5, true), Select);
        assert_eq!(open_step(4, 3, 5, true), Wait);
        assert_eq!(open_step(0, 3, 5, true), Wait);
        assert_eq!(open_step(3, 3, 3, true), Wait);
    }
    #[test]
    fn interface_number_alone_does_not_prove_video() {
        let mut bytes = [
            9, 2, 27, 0, 2, 5, 0, 128, 50, 9, 4, 1, 0, 2, 255, 254, 2, 0, 9, 4, 2, 0, 2, 255, 253,
            1, 0,
        ];
        assert_eq!(
            parse(&bytes).unwrap(),
            Configuration {
                value: 5,
                video: None,
                mux: true
            }
        );
        bytes[24] = 42;
        assert_eq!(parse(&bytes).unwrap().video, Some(2));
        bytes[20] = 3;
        assert_eq!(parse(&bytes).unwrap().video, Some(3));
        bytes[21] = 1;
        assert_eq!(parse(&bytes).unwrap().video, None);
    }
    #[test]
    fn malformed_descriptors_do_not_loop_or_overrun() {
        for length in [0, 1, 2, 8, 10, 255] {
            assert!(
                parse(&[
                    9, 2, 18, 0, 1, 1, 0, 128, 50, length, 4, 1, 0, 2, 255, 42, 1, 0
                ])
                .is_err()
            );
        }
        assert!(parse(&[9, 2, 18, 0, 1, 1, 0, 128, 50]).is_err());
    }
}

#[cfg(test)]
mod endpoint_tests {
    use super::*;
    #[test]
    fn only_selected_bulk_pair_with_mux() {
        let mut bytes = [
            9, 2, 48, 0, 2, 5, 0, 128, 50, 9, 4, 1, 0, 1, 255, 254, 2, 0, 7, 5, 129, 2, 0, 2, 0, 9,
            4, 2, 0, 2, 255, 42, 1, 0, 7, 5, 134, 2, 0, 2, 0, 7, 5, 5, 2, 0, 2, 0,
        ];
        assert_eq!(
            pipes(&bytes).unwrap(),
            Some(Pipes {
                config: 5,
                interface: 2,
                input: 134,
                output: 5
            })
        );
        for (i, value) in [(15, 0), (27, 1), (36, 0), (37, 3), (43, 135)] {
            let mut bad = bytes;
            bad[i] = value;
            assert!(pipes(&bad).is_err());
        }
        bytes[31] = 253;
        assert_eq!(pipes(&bytes).unwrap(), None);
    }
}
