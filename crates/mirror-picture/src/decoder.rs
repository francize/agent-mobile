//! Media Foundation's own H.264 decoder, which runs on the processor here.
//!
//! It is made for films and keeps pictures back. It gives each one at once only in its low-latency mode
//! and only if the stream says that its pictures come in order, which phones do not. On Windows Server
//! 2025 it kept 12 back with the mode alone, and 19 with the word alone.

use std::mem::ManuallyDrop;
use std::slice;

use windows::Win32::Graphics::{Direct3D::D3D_DRIVER_TYPE_HARDWARE, Direct3D11::*};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CO_MTA_USAGE_COOKIE, CoCreateInstance, CoDecrementMTAUsage,
    CoIncrementMTAUsage,
};
use windows::core::{Error, Interface, Result};

fn attach_gpu(transform: &IMFTransform) -> Result<IMFDXGIDeviceManager> {
    let mut device = None;
    let mut manager = None;
    let mut token = 0;
    // SAFETY: the device manager holds the device and outlives the transform.
    unsafe {
        D3D11CreateDevice(
            None,
            D3D_DRIVER_TYPE_HARDWARE,
            Default::default(),
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
        let device = device.ok_or_else(Error::empty)?;
        let _ = device
            .cast::<ID3D11Multithread>()?
            .SetMultithreadProtected(true);
        MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        let manager = manager.ok_or_else(Error::empty)?;
        manager.ResetDevice(&device, token)?;
        transform.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)?;
        Ok(manager)
    }
}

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
    _manager: Option<IMFDXGIDeviceManager>,
    _system: System,
}

impl Decoder {
    /// Fails on a Windows without media features, such as the N editions and plain servers.
    pub fn new() -> Result<Self> {
        Self::open(true)
    }

    fn open(low_latency: bool) -> Result<Self> {
        Self::create(low_latency, false)
    }

    /// Requests DXVA. The driver can still choose software decoding.
    pub fn with_gpu() -> Result<Self> {
        Self::create(true, true)
    }

    fn create(low_latency: bool, gpu: bool) -> Result<Self> {
        let system = System::start()?;
        let manager;
        // SAFETY: calls on objects that were just made, with constants of the system.
        let transform = unsafe {
            let transform: IMFTransform =
                CoCreateInstance(&CLSID_MSH264DecoderMFT, None, CLSCTX_INPROC_SERVER)?;
            manager = gpu.then(|| attach_gpu(&transform)).transpose()?;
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
            _manager: manager,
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
        // SAFETY: the current output type is set. DXVA can supply its own samples.
        let info = unsafe { self.transform.GetOutputStreamInfo(0)? };
        let provided = info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0;
        if !provided && self.out.is_none() {
            self.out = Some(sample(info.cbSize as usize)?);
        }
        let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
            pSample: ManuallyDrop::new(self.out.clone()),
            ..Default::default()
        }];
        let mut status = 0;
        // SAFETY: one buffer for the one output, and both locals outlive the call.
        let result = unsafe { self.transform.ProcessOutput(0, &mut buffers, &mut status) };
        let [buffer] = buffers;
        let output = ManuallyDrop::into_inner(buffer.pSample);
        drop(ManuallyDrop::into_inner(buffer.pEvents));
        match result {
            Ok(()) => {
                let sample = output.ok_or_else(Error::empty)?;
                if provided {
                    // SAFETY: copy the texture to tightly packed NV12 before releasing the sample.
                    unsafe {
                        let buffer = sample.GetBufferByIndex(0)?.cast::<IMF2DBuffer>()?;
                        let mut data = vec![0; buffer.GetContiguousLength()? as usize];
                        buffer.ContiguousCopyTo(&mut data)?;
                        let Layout { width, height, .. } = self.layout;
                        Ok(Some(Frame {
                            width,
                            height,
                            stride: width as usize,
                            data,
                        }))
                    }
                } else {
                    self.layout.read(&sample).map(Some)
                }
            }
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
        // SAFETY: the sample has the one buffer that `sample` gave it.
        let buffer = unsafe { sample.GetBufferByIndex(0)? };
        let data = with_bytes(&buffer, |bytes| {
            bytes.get(..self.stride * rows).map(<[u8]>::to_vec)
        })?;
        // The next picture is written behind what the buffer holds, so it must be empty again.
        // SAFETY: no length is shorter.
        unsafe { buffer.SetCurrentLength(0)? };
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
    /// level of an iPhone 14 Plus, up to 4 reference frames, and no word about the order.
    const LONG: &[u8] = include_bytes!("../clips/long.h264");
    const LONG_SIZE: (u32, u32) = (1296, 2816);
    /// From `ffmpeg -i long.h264 -pix_fmt nv12 -f framehash -hash crc32 -`. All decoders must agree.
    const LONG_SUMS: [u32; 30] = [
        0x8b04_04e1,
        0x6a4a_1588,
        0xfb56_8bb8,
        0x8c75_1734,
        0xbccb_e4e0,
        0xda9f_65c1,
        0x6c98_3098,
        0x55dc_8713,
        0x7962_1aec,
        0xb46c_4dae,
        0xd0eb_b46c,
        0xbc83_ddfe,
        0x0dce_c173,
        0x8e01_2dfe,
        0xc569_709b,
        0x3f4c_3173,
        0x82f4_1fc3,
        0x675e_7713,
        0x33b9_034e,
        0xc7c5_0173,
        0x72db_0c15,
        0x7688_1dfe,
        0xc396_1098,
        0x7e2e_3e28,
        0x02b7_a16d,
        0x5de0_8984,
        0x07c4_934d,
        0xfde1_d2a5,
        0xb689_8fc0,
        0xd2da_5734,
    ];
    const SMALL: &[u8] = include_bytes!("../clips/small.h264");
    const SMALL_SIZE: (u32, u32) = (640, 1392);
    const SMALL_SUMS: [u32; 6] = [
        0x0793_b989,
        0x187b_a22d,
        0x2574_d10a,
        0x971b_530a,
        0xc79a_c474,
        0x771f_5528,
    ];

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

    fn check(frames: &[Frame], size: (u32, u32), sum: u32) {
        let [frame] = frames else {
            panic!("{} pictures came out", frames.len());
        };
        assert_eq!((frame.width, frame.height), size);
        let rows = frame.data.chunks(frame.stride);
        assert_eq!(rows.len(), size.1 as usize * 3 / 2);
        let mut seen = flate2::Crc::new();
        rows.for_each(|row| seen.update(&row[..size.0 as usize]));
        assert_eq!(seen.sum(), sum);
    }

    #[test]
    fn every_picture_comes_out_at_once_and_in_order() {
        let pictures = pictures(LONG);
        assert_eq!(pictures.len(), LONG_SUMS.len());
        let mut decoder = Decoder::new().unwrap();
        let started = Instant::now();
        for (picture, sum) in pictures.iter().zip(LONG_SUMS) {
            check(&decoder.decode(picture).unwrap(), LONG_SIZE, sum);
        }
        println!("{:?} a picture", started.elapsed() / LONG_SUMS.len() as u32);
    }

    /// If this fails, Windows has learned to do without one of the two.
    #[test]
    fn it_would_wait_without_the_mode_or_without_the_word() {
        let first = &pictures(LONG)[0];
        let mut without_mode = Decoder::open(false).unwrap();
        assert_eq!(without_mode.decode(first).unwrap(), []);
        let mut without_word = Decoder::new().unwrap();
        assert_eq!(without_word.feed(first).unwrap(), []);
    }

    #[test]
    fn the_size_can_change_on_the_way() {
        let mut decoder = Decoder::new().unwrap();
        for _ in 0..2 {
            for (picture, sum) in pictures(LONG).iter().zip(LONG_SUMS).take(3) {
                check(&decoder.decode(picture).unwrap(), LONG_SIZE, sum);
            }
            for (picture, sum) in pictures(SMALL).iter().zip(SMALL_SUMS) {
                check(&decoder.decode(picture).unwrap(), SMALL_SIZE, sum);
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
                SMALL_SUMS[0],
            );
        }
    }

    #[test]
    fn decoders_can_follow_and_accompany_each_other() {
        drop(Decoder::new().unwrap());
        let work = || {
            let mut decoder = Decoder::new().unwrap();
            for (picture, sum) in pictures(SMALL).iter().zip(SMALL_SUMS) {
                check(&decoder.decode(picture).unwrap(), SMALL_SIZE, sum);
            }
        };
        std::thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(work);
            }
        });
    }
}
