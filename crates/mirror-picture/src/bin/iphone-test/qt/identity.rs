// USB strings can include trailing UTF-16 NUL padding in their declared length.
// Keep every significant digit, including leading zeroes. Never accept a prefix.
pub(super) fn canonical(bytes: &[u8]) -> Option<String> {
    let s = std::str::from_utf8(bytes).ok()?.trim_end_matches('\0');
    let digits = if s.len() == 25 && s.as_bytes()[8] == b'-' {
        s.replacen('-', "", 1)
    } else {
        s.to_owned()
    };
    (matches!(digits.len(), 24 | 40) && digits.bytes().all(|c| c.is_ascii_hexdigit()))
        .then_some(digits)
}

pub(super) fn same_id(raw: &[u8], expected: &str) -> bool {
    canonical(raw)
        .zip(canonical(expected.as_bytes()))
        .is_some_and(|(a, b)| a.eq_ignore_ascii_case(&b))
}

pub(super) fn raw_id(data: &[u8], expected: &str) -> bool {
    data.len() >= 4
        && data[0] as usize == data.len()
        && data[1] == 3
        && data.len().is_multiple_of(2)
        && data[3..].iter().step_by(2).all(|&b| b == 0)
        && same_id(
            &data[2..].iter().step_by(2).copied().collect::<Vec<_>>(),
            expected,
        )
}

pub(super) fn shape(data: &[u8]) -> String {
    let len = data.len();
    let end = data.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
    let other = data[..end]
        .iter()
        .filter(|&&b| !b.is_ascii_hexdigit() && b != b'-')
        .count();
    format!("len={len} pad={} other={other}", len - end)
}

// Pass only one literal instance to PnPUtil. Never pass a hardware ID or a wildcard.
pub(super) fn mux_instance(id: &str) -> bool {
    let Some((prefix, suffix)) = id.rsplit_once('\\') else {
        return false;
    };
    prefix.eq_ignore_ascii_case(r"USB\VID_05AC&PID_12A8&MI_01")
        && !suffix.is_empty()
        && suffix.bytes().all(|b| b.is_ascii_hexdigit() || b == b'&')
        && suffix.bytes().any(|b| b.is_ascii_hexdigit())
}

#[test]
fn only_literal_mux_children_are_allowed() {
    assert!(mux_instance(r"USB\VID_05AC&PID_12A8&MI_01\6&FADE&0&0001"));
    for id in [
        r"USB\VID_05AC&PID_12A8\FADE",
        r"USB\VID_05AC&PID_12A8&MI_02\FADE",
        r"USB\VID_05AC&PID_12A8&MI_01\",
        r"USB\VID_05AC&PID_12A8&MI_01\*",
        r"USB\VID_05AC&PID_12A8&MI_01\FADE /reboot",
    ] {
        assert!(!mux_instance(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const EXPECTED: &str = "00000000-ABCDEF0123456789";
    const USB: &[u8] = b"00000000abcdef0123456789";
    #[test]
    fn complete_identity_with_padding() {
        assert!(same_id(USB, EXPECTED));
        assert!(same_id(&[USB, &[0; 16]].concat(), EXPECTED));
        assert!(same_id(&[b'a'; 40], &"A".repeat(40)));
        assert_eq!(shape(&[USB, &[0; 16]].concat()), "len=40 pad=16 other=0");
    }
    #[test]
    fn refuse_wrong_identity_or_hidden_suffix() {
        assert!(!same_id(&USB[1..], EXPECTED));
        assert!(!same_id(USB, "00000000-ABCDEF0123456788"));
        assert!(!same_id(&[USB, b"\0A"].concat(), EXPECTED));
        assert!(!same_id(b"00000000abcdef012345678\0", EXPECTED));
        assert!(!same_id(b"", ""));
    }
    #[test]
    fn check_wire_encoding() {
        let mut raw = vec![54, 3];
        for &b in USB {
            raw.extend([b, 0]);
        }
        raw.extend([0; 4]);
        assert!(raw_id(&raw, EXPECTED));
        assert!(!raw_id(&raw[..52], EXPECTED));
        raw[3] = 1;
        assert!(!raw_id(&raw, EXPECTED));
    }
}
