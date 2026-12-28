//! Media Foundation's own H.264 decoder, which runs on the processor here.
//!
//! Phones do not say that their pictures come in order, so a decoder that is made for films waits for
//! several before it shows the first. Its low-latency mode is what makes it give each one at once.

use std::mem::ManuallyDrop;
use std::slice;

use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CO_MTA_USAGE_COOKIE, CoCreateInstance, CoDecrementMTAUsage,
    CoIncrementMTAUsage,
};
use windows::core::{Error, Result};

use crate::order::say_in_order;

/// Of 100 ns. The decoder only wants to see time pass.
const STEP: i64 = 10_000_000 / 60;

/// A picture as the decoder leaves it: whole blocks of 16, so it may be larger than the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// Bytes from one row to the next.
    pub stride: usize,
    /// `height` rows of brightness, then half as many of colour (NV12).
    pub data: Vec<u8>,
}

/// Belongs to the thread that made it.
pub struct Decoder {
    transform: IMFTransform,
    layout: Layout,
    /// What the decoder writes the next picture to.
    out: Option<IMFSample>,
    time: i64,
    // Last, because the others must be gone before it ends.
    _system: System,
}

impl Decoder {
    /// Fails on a Windows without media features, such as the N editions and plain servers.
    pub fn new() -> Result<Self> {
        Self::open(true)
    }

    fn open(low_latency: bool) -> Result<Self> {
        let system = System::start()?;
        // SAFETY: calls on objects that were just made, with constants of the system.
        let transform = unsafe {
            let transform: IMFTransform =
                CoCreateInstance(&CLSID_MSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)?;
            let settings = transform.GetAttributes()?;
            settings.SetUINT32(&CODECAPI_AVLowLatencyMode, low_latency.into())?;
            let input = MFCreateMediaType()?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            transform.SetInputType(0, &input, 0)?;
            transform
        };
        let layout = choose_output(&transform)?;
        // SAFETY: a message without a parameter, to a transform with both of its types.
        unsafe { transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)? };
        Ok(Self {
            transform,
            layout,
            out: None,
            time: 0,
            _system: system,
        })
    }

    /// Takes one whole picture with start codes, a key picture with its parameter sets in front.
    /// Returns what can be shown now, which is that picture. After an error, or after a picture that
    /// was lost on the way, go on with a key picture.
    pub fn decode(&mut self, picture: &[u8]) -> Result<Vec<Frame>> {
        self.feed(&say_in_order(picture))
    }

    fn feed(&mut self, picture: &[u8]) -> Result<Vec<Frame>> {
        let input = sample(picture.len())?;
        fill(&input, picture)?;
        // SAFETY: calls on live objects. The transform keeps its own reference to the input.
        unsafe {
            input.SetSampleTime(self.time)?;
            input.SetSampleDuration(STEP)?;
            self.transform.ProcessInput(0, &input, 0)?;
        }
        self.time += STEP;
        let mut frames = Vec::new();
        while let Some(frame) = self.take()? {
            frames.push(frame);
        }
        Ok(frames)
    }

    fn take(&mut self) -> Result<Option<Frame>> {
        match self.fetch() {
            // A new size. The decoder has kept the picture and wants to be asked again.
            Err(error) if error.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                self.layout = choose_output(&self.transform)?;
                self.out = None;
                self.fetch()
            }
            other => other,
        }
    }

    fn fetch(&mut self) -> Result<Option<Frame>> {
        let out = match &self.out {
            Some(out) => out,
            None => {
                // SAFETY: a call on the live transform.
                let size = unsafe { self.transform.GetOutputStreamInfo(0)? }.cbSize;
                self.out.insert(sample(size as usize)?)
            }
        };
        let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
            pSample: ManuallyDrop::new(Some(out.clone())),
            ..Default::default()
        }];
        let mut status = 0;
        // SAFETY: one buffer for the one output, and both locals outlive the call.
        let result = unsafe { self.transform.ProcessOutput(0, &mut buffers, &mut status) };
        let [buffer] = buffers;
        drop(ManuallyDrop::into_inner(buffer.pSample));
        drop(ManuallyDrop::into_inner(buffer.pEvents));
        match result {
            Ok(()) => self.layout.read(out).map(Some),
            Err(error) if error.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(None),
            Err(error) => Err(error),
        }
    }
}

/// COM and Media Foundation. Leaves the choice of an apartment to the thread, because one that has
/// windows needs its own kind.
struct System(CO_MTA_USAGE_COOKIE);

impl System {
    fn start() -> Result<Self> {
        // SAFETY: both are undone in `drop`, and the second only if it succeeded.
        unsafe {
            let system = CoIncrementMTAUsage()?;
            if let Err(error) = MFStartup(MF_VERSION, MFSTARTUP_LITE) {
                let _ = CoDecrementMTAUsage(system);
                return Err(error);
            }
            Ok(Self(system))
        }
    }
}

impl Drop for System {
    fn drop(&mut self) {
        // SAFETY: undoes `start`. The decoder's objects are gone by now.
        unsafe {
            let _ = MFShutdown();
            let _ = CoDecrementMTAUsage(self.0);
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Layout {
    width: u32,
    height: u32,
    stride: usize,
}

impl Layout {
    fn read(self, sample: &IMFSample) -> Result<Frame> {
        let rows = self.height as usize + self.height.div_ceil(2) as usize;
        // SAFETY: a call on a live sample.
        let buffer = unsafe { sample.ConvertToContiguousBuffer()? };
        let data = with_bytes(&buffer, |bytes| {
            bytes.get(..self.stride * rows).map(<[u8]>::to_vec)
        })?;
        Ok(Frame {
            width: self.width,
            height: self.height,
            stride: self.stride,
            data: data.ok_or_else(|| Error::from_hresult(MF_E_BUFFERTOOSMALL))?,
        })
    }
}

/// Every decoder offers NV12, which screens and encoders take as well.
fn choose_output(transform: &IMFTransform) -> Result<Layout> {
    for index in 0.. {
        // SAFETY: calls on live objects. The index ends with an error after the last type.
        unsafe {
            let kind = transform.GetOutputAvailableType(0, index)?;
            if kind.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12 {
                continue;
            }
            transform.SetOutputType(0, &kind, 0)?;
            let size = kind.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let width = (size >> 32) as u32;
            let stride = kind.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(width);
            return Ok(Layout {
                width,
                height: size as u32,
                stride: stride as usize,
            });
        }
    }
    unreachable!("the list of types ends")
}

fn sample(size: usize) -> Result<IMFSample> {
    let size = u32::try_from(size).map_err(|_| Error::from_hresult(MF_E_BUFFERTOOSMALL))?;
    // SAFETY: plain arguments, and calls on the objects that were just made.
    unsafe {
        let sample = MFCreateSample()?;
        sample.AddBuffer(&MFCreateMemoryBuffer(size)?)?;
        Ok(sample)
    }
}

fn fill(sample: &IMFSample, data: &[u8]) -> Result<()> {
    // SAFETY: the sample has the one buffer that `sample` gave it, of this size.
    let buffer = unsafe { sample.GetBufferByIndex(0)? };
    with_bytes(&buffer, |bytes| bytes[..data.len()].copy_from_slice(data))?;
    // SAFETY: that many bytes were just written.
    unsafe { buffer.SetCurrentLength(data.len() as u32) }
}

fn with_bytes<T>(buffer: &IMFMediaBuffer, work: impl FnOnce(&mut [u8]) -> T) -> Result<T> {
    let mut start = std::ptr::null_mut();
    let mut size = 0;
    // SAFETY: between the two calls the memory is ours alone, and the slice ends before the second.
    unsafe {
        buffer.Lock(&mut start, Some(&mut size), None)?;
        let result = work(slice::from_raw_parts_mut(start, size as usize));
        buffer.Unlock()?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    /// Made on a Mac with Apple's encoder, which is also the one in the phone: the size, profile and
    /// level of an iPhone 14 Plus, up to 4 reference frames, and no word about the order. Every
    /// picture is one shade of grey.
    const LONG: &[u8] = include_bytes!("../clips/long.h264");
    const LONG_SIZE: (u32, u32) = (1296, 2816);
    const LONG_SHADES: [u8; 30] = [
        29, 35, 39, 46, 49, 55, 61, 66, 71, 76, 81, 86, 92, 97, 102, 107, 112, 117, 122, 128, 133,
        138, 143, 148, 153, 159, 164, 169, 174, 179,
    ];
    const SMALL: &[u8] = include_bytes!("../clips/small.h264");
    const SMALL_SIZE: (u32, u32) = (640, 1392);
    const SMALL_SHADES: [u8; 6] = [188, 181, 174, 167, 160, 154];

    /// The clips have one slice to a picture, so a picture ends after each slice.
    fn pictures(clip: &[u8]) -> Vec<Vec<u8>> {
        const START: [u8; 4] = [0, 0, 0, 1];
        let mut pictures = vec![Vec::new()];
        let mut starts: Vec<usize> = (0..clip.len())
            .filter(|&at| clip[at..].starts_with(&START))
            .collect();
        starts.push(clip.len());
        for unit in starts.windows(2) {
            let unit = &clip[unit[0]..unit[1]];
            pictures.last_mut().unwrap().extend_from_slice(unit);
            if matches!(unit[4] & 0x1f, 1 | 5) {
                pictures.push(Vec::new());
            }
        }
        pictures.pop();
        pictures
    }

    fn check(frames: &[Frame], size: (u32, u32), shade: u8) {
        let [frame] = frames else {
            panic!("{} pictures came out", frames.len());
        };
        assert_eq!((frame.width, frame.height), size);
        let (width, height) = (size.0 as usize, size.1 as usize);
        assert_eq!(frame.data.len(), frame.stride * height * 3 / 2);
        for (row, column) in [(0, 0), (height / 2, width / 2), (height - 1, width - 1)] {
            let seen = frame.data[row * frame.stride + column];
            assert!(seen.abs_diff(shade) < 2, "{seen} instead of {shade}");
        }
        let colour = frame.data[height * frame.stride];
        assert!(colour.abs_diff(128) < 2, "{colour} is not grey");
    }

    #[test]
    fn every_picture_comes_out_at_once_and_in_order() {
        let pictures = pictures(LONG);
        assert_eq!(pictures.len(), LONG_SHADES.len());
        let mut decoder = Decoder::new().unwrap();
        let started = Instant::now();
        for (picture, shade) in pictures.iter().zip(LONG_SHADES) {
            check(&decoder.decode(picture).unwrap(), LONG_SIZE, shade);
        }
        println!(
            "{:?} a picture",
            started.elapsed() / LONG_SHADES.len() as u32
        );
    }

    /// TEMPORARY: what makes the decoder wait.
    #[test]
    fn measure() {
        for low in [true, false] {
            for said in [true, false] {
                for marked in [true, false] {
                    let mut decoder = Decoder::open(low).unwrap();
                    let mut counts = Vec::new();
                    let mut late = 0;
                    for picture in pictures(LONG) {
                        let mut picture = if said {
                            say_in_order(&picture)
                        } else {
                            picture
                        };
                        if marked {
                            picture.extend([0, 0, 0, 1, 9, 0xf0]);
                        }
                        let count = decoder.feed(&picture).map_or(99, |frames| frames.len());
                        counts.push(count);
                        if count == 0 {
                            std::thread::sleep(std::time::Duration::from_millis(60));
                            late += usize::from(matches!(decoder.take(), Ok(Some(_))));
                        }
                    }
                    println!(
                        "MEASURE low={low} said={said} marked={marked} late={late} {counts:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn without_the_low_latency_mode_it_would_wait() {
        let mut decoder = Decoder::open(false).unwrap();
        let first = decoder.decode(&pictures(LONG)[0]).unwrap();
        assert_eq!(first.len(), 0);
    }

    #[test]
    fn the_size_can_change_on_the_way() {
        let mut decoder = Decoder::new().unwrap();
        for _ in 0..2 {
            for (picture, shade) in pictures(LONG).iter().zip(LONG_SHADES).take(3) {
                check(&decoder.decode(picture).unwrap(), LONG_SIZE, shade);
            }
            for (picture, shade) in pictures(SMALL).iter().zip(SMALL_SHADES) {
                check(&decoder.decode(picture).unwrap(), SMALL_SIZE, shade);
            }
        }
    }

    #[test]
    fn a_key_picture_helps_after_nonsense() {
        let small = pictures(SMALL);
        let mut decoder = Decoder::new().unwrap();
        let nonsense: [&[u8]; 4] = [&[], &[7; 100], &[0, 0, 0, 1, 0x65, 1, 2, 3], &small[3]];
        for bytes in nonsense {
            let _ = decoder.decode(bytes);
            check(
                &decoder.decode(&small[0]).unwrap(),
                SMALL_SIZE,
                SMALL_SHADES[0],
            );
        }
    }

    #[test]
    fn decoders_can_follow_and_accompany_each_other() {
        drop(Decoder::new().unwrap());
        let work = || {
            let mut decoder = Decoder::new().unwrap();
            for (picture, shade) in pictures(SMALL).iter().zip(SMALL_SHADES) {
                check(&decoder.decode(picture).unwrap(), SMALL_SIZE, shade);
            }
        };
        std::thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(work);
            }
        });
    }
}
