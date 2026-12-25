//! Neutral host-side video framing: `flags(u8) | pts_us(u64 LE) | Annex-B H.264`,
//! plus the text messages of the `/ws/video` socket.

pub const FRAME_HEADER_LEN: usize = 9;

/// Frame flag bits, numerically equal to Android `MediaCodec.BUFFER_FLAG_*`.
pub struct FrameFlags;

impl FrameFlags {
    pub const KEY_FRAME: u8 = 1;
    pub const CODEC_CONFIG: u8 = 2;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoFrame {
    pub flags: u8,
    pub pts_us: u64,
    pub data: Vec<u8>,
}

pub fn parse_video_frame(payload: &[u8]) -> Result<VideoFrame, String> {
    if payload.len() < FRAME_HEADER_LEN {
        return Err(format!("frame payload too short: {}", payload.len()));
    }
    let (header, data) = payload.split_at(FRAME_HEADER_LEN);
    let mut pts = [0u8; 8];
    pts.copy_from_slice(&header[1..]);
    Ok(VideoFrame {
        flags: header[0],
        pts_us: u64::from_le_bytes(pts),
        data: data.to_vec(),
    })
}

pub fn encode_video_frame(flags: u8, pts_us: u64, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(FRAME_HEADER_LEN + data.len());
    out.push(flags);
    out.extend_from_slice(&pts_us.to_le_bytes());
    out.extend_from_slice(data);
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientVideoMsg {
    DumpFormat,
    Start,
    RequestKeyframe,
    Ka,
    Unknown(String),
}

pub fn parse_client_text(text: &str) -> ClientVideoMsg {
    match text.trim() {
        "dump_format" => ClientVideoMsg::DumpFormat,
        "start" => ClientVideoMsg::Start,
        "request_keyframe" => ClientVideoMsg::RequestKeyframe,
        "ka" => ClientVideoMsg::Ka,
        other => ClientVideoMsg::Unknown(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_round_trips_with_little_endian_pts() {
        let bytes = encode_video_frame(FrameFlags::KEY_FRAME, 0x0102_0304_0506_0708, b"nal");
        assert_eq!(bytes[..9], [1, 8, 7, 6, 5, 4, 3, 2, 1]);
        let frame = parse_video_frame(&bytes).unwrap();
        assert_eq!((frame.flags, frame.data.as_slice()), (1, &b"nal"[..]));
        assert_eq!(frame.pts_us, 0x0102_0304_0506_0708);
        assert!(parse_video_frame(&bytes[..8]).is_err());
    }

    #[test]
    fn client_text_maps_every_supported_message() {
        assert_eq!(parse_client_text("dump_format"), ClientVideoMsg::DumpFormat);
        assert_eq!(parse_client_text(" start "), ClientVideoMsg::Start);
        assert_eq!(
            parse_client_text("request_keyframe"),
            ClientVideoMsg::RequestKeyframe
        );
        assert_eq!(parse_client_text("ka"), ClientVideoMsg::Ka);
        assert_eq!(parse_client_text("x"), ClientVideoMsg::Unknown("x".into()));
    }
}
