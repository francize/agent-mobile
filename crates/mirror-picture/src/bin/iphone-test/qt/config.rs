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

#[cfg(test)]
mod tests {
    use super::*;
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
