//! ADB sync protocol pure frame builders (STAT/SEND/DATA/DONE/RECV).

use byteorder::{LittleEndian, WriteBytesExt};

/// Max DATA payload size used by ADB sync (64 KiB).
pub const SYNC_DATA_MAX: usize = 64 * 1024;

/// Encode `STAT` request for a remote path.
pub fn encode_stat(remote_path: &str) -> Vec<u8> {
    let path = remote_path.as_bytes();
    let mut out = Vec::with_capacity(8 + path.len());
    out.extend_from_slice(b"STAT");
    out.write_u32::<LittleEndian>(path.len() as u32).unwrap();
    out.extend_from_slice(path);
    out
}

/// Decode 16-byte `STAT` response: `STAT` + mode + size + mtime (u32 LE each).
pub fn decode_stat_response(buf: &[u8]) -> Result<(u32, u32, u32), String> {
    if buf.len() < 16 {
        return Err(format!("STAT response too short: {}", buf.len()));
    }
    if &buf[..4] != b"STAT" {
        return Err(format!(
            "expected STAT id, got {:?}",
            String::from_utf8_lossy(&buf[..4])
        ));
    }
    let mode = u32::from_le_bytes(buf[4..8].try_into().unwrap());
    let size = u32::from_le_bytes(buf[8..12].try_into().unwrap());
    let mtime = u32::from_le_bytes(buf[12..16].try_into().unwrap());
    Ok((mode, size, mtime))
}

/// Encode `SEND` header: `SEND` + u32 path_and_mode length + `path,mode` string.
pub fn encode_send(remote_path: &str, mode: u32) -> Vec<u8> {
    let path_mode = format!("{},{}", remote_path, mode);
    let body = path_mode.as_bytes();
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(b"SEND");
    out.write_u32::<LittleEndian>(body.len() as u32).unwrap();
    out.extend_from_slice(body);
    out
}

/// Encode a `DATA` chunk: `DATA` + u32 len + bytes.
pub fn encode_data_chunk(data: &[u8]) -> Vec<u8> {
    assert!(data.len() <= SYNC_DATA_MAX);
    let mut out = Vec::with_capacity(8 + data.len());
    out.extend_from_slice(b"DATA");
    out.write_u32::<LittleEndian>(data.len() as u32).unwrap();
    out.extend_from_slice(data);
    out
}

/// Encode `DONE` with mtime.
pub fn encode_done(mtime: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(8);
    out.extend_from_slice(b"DONE");
    out.write_u32::<LittleEndian>(mtime).unwrap();
    out
}

/// Encode `RECV` request for pull.
pub fn encode_recv(remote_path: &str) -> Vec<u8> {
    let path = remote_path.as_bytes();
    let mut out = Vec::with_capacity(8 + path.len());
    out.extend_from_slice(b"RECV");
    out.write_u32::<LittleEndian>(path.len() as u32).unwrap();
    out.extend_from_slice(path);
    out
}

/// Decode a sync packet id (4 bytes) + length (u32 LE).
pub fn decode_packet_header(buf: &[u8]) -> Result<([u8; 4], u32), String> {
    if buf.len() < 8 {
        return Err("sync packet header needs 8 bytes".into());
    }
    let mut id = [0u8; 4];
    id.copy_from_slice(&buf[..4]);
    let len = u32::from_le_bytes(buf[4..8].try_into().unwrap());
    Ok((id, len))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_roundtrip_shape() {
        let req = encode_stat("/data/local/tmp/foo");
        assert_eq!(&req[..4], b"STAT");
        let path_len = u32::from_le_bytes(req[4..8].try_into().unwrap()) as usize;
        assert_eq!(&req[8..], b"/data/local/tmp/foo");
        assert_eq!(path_len, b"/data/local/tmp/foo".len());

        let mut resp = Vec::new();
        resp.extend_from_slice(b"STAT");
        resp.extend_from_slice(&0o100644u32.to_le_bytes());
        resp.extend_from_slice(&1234u32.to_le_bytes());
        resp.extend_from_slice(&999u32.to_le_bytes());
        let (mode, size, mtime) = decode_stat_response(&resp).unwrap();
        assert_eq!(mode, 0o100644);
        assert_eq!(size, 1234);
        assert_eq!(mtime, 999);
    }

    #[test]
    fn send_data_done_frames() {
        let send = encode_send("/sdcard/a.txt", 0o644);
        assert_eq!(&send[..4], b"SEND");
        let chunk = encode_data_chunk(b"hello");
        assert_eq!(&chunk[..4], b"DATA");
        assert_eq!(&chunk[8..], b"hello");
        let done = encode_done(1_700_000_000);
        assert_eq!(&done[..4], b"DONE");
    }

    #[test]
    fn recv_and_header() {
        let r = encode_recv("/sdcard/b.bin");
        assert_eq!(&r[..4], b"RECV");
        let (id, len) = decode_packet_header(b"DATA\x05\x00\x00\x00xxxxx").unwrap();
        assert_eq!(&id, b"DATA");
        assert_eq!(len, 5);
    }
}
