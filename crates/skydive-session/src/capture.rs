//! The default input device of this Mac, as 20 ms frames of 48 kHz mono.
use anyhow::{Context, Result, bail};
use cpal::{
    Device, FromSample, SampleFormat, SizedSample, Stream, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use tokio::sync::mpsc::UnboundedSender;

pub(crate) const SAMPLE_RATE: u32 = 48_000;
/// 20 ms.
pub(crate) const FRAME_SAMPLES: usize = 960;

/// Records until the result is dropped. Can block while the system asks for permission.
///
/// A device that fails later just falls silent. The receiver has to notice.
pub(crate) fn open(frames: UnboundedSender<Vec<i16>>) -> Result<Stream> {
    let device = cpal::default_host()
        .default_input_device()
        .context("no input device")?;
    let config = device.default_input_config()?;
    let start = match config.sample_format() {
        SampleFormat::F32 => start::<f32>,
        SampleFormat::I16 => start::<i16>,
        SampleFormat::I32 => start::<i32>,
        other => bail!("unsupported sample format {other}"),
    };
    start(&device, config.config(), frames)
}

fn start<T>(
    device: &Device,
    config: StreamConfig,
    frames: UnboundedSender<Vec<i16>>,
) -> Result<Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let mut framer = Framer::new(config.channels.into(), config.sample_rate, frames);
    let stream = device.build_input_stream(
        config,
        move |samples: &[T], _: &_| framer.push(samples),
        |e| tracing::warn!("microphone: {e}"),
        None,
    )?;
    stream.play()?;
    Ok(stream)
}

/// Mixes the channels, brings them to 48 kHz by linear interpolation and cuts frames. Runs on the
/// audio system's thread.
struct Framer {
    channels: usize,
    /// Distance of two output samples, counted in input samples.
    step: f64,
    /// Where the next output sample lies between `last`, at 0, and the next input sample, at 1.
    position: f64,
    last: f32,
    frame: Vec<i16>,
    frames: UnboundedSender<Vec<i16>>,
}

impl Framer {
    fn new(channels: usize, rate: u32, frames: UnboundedSender<Vec<i16>>) -> Self {
        Self {
            channels: channels.max(1),
            step: f64::from(rate) / f64::from(SAMPLE_RATE),
            // There is nothing before the first sample.
            position: 1.0,
            last: 0.0,
            frame: Vec::with_capacity(FRAME_SAMPLES),
            frames,
        }
    }

    fn push<T: SizedSample>(&mut self, samples: &[T])
    where
        f32: FromSample<T>,
    {
        for sample in samples.chunks_exact(self.channels) {
            let sum: f32 = sample.iter().map(|&s| f32::from_sample_(s)).sum();
            self.sample(sum / self.channels as f32);
        }
    }

    fn sample(&mut self, next: f32) {
        while self.position < 1.0 {
            let value = self.last + (next - self.last) * self.position as f32;
            self.frame
                .push((value.clamp(-1.0, 1.0) * 32767.0).round() as i16);
            self.position += self.step;
            if self.frame.len() == FRAME_SAMPLES {
                let next = Vec::with_capacity(FRAME_SAMPLES);
                // Nobody may be listening any more. The device closes soon.
                let _ = self.frames.send(std::mem::replace(&mut self.frame, next));
            }
        }
        self.position -= 1.0;
        self.last = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::TAU;
    use tokio::sync::mpsc::unbounded_channel;

    /// Feeds `samples` in buffers of an awkward size and gives the frames.
    fn frames<T: SizedSample>(channels: usize, rate: u32, samples: &[T]) -> Vec<Vec<i16>>
    where
        f32: FromSample<T>,
    {
        let (sender, mut receiver) = unbounded_channel();
        let mut framer = Framer::new(channels, rate, sender);
        for buffer in samples.chunks(channels * 471) {
            framer.push(buffer);
        }
        std::iter::from_fn(|| receiver.try_recv().ok()).collect()
    }

    fn tone(rate: u32, samples: u32) -> Vec<f32> {
        let sample = |i| (f64::from(i) / f64::from(rate) * 440.0 * TAU).sin() * 0.5;
        (0..samples).map(|i| sample(i) as f32).collect()
    }

    #[test]
    fn the_right_rate_passes_unchanged() {
        let input = tone(48_000, 4 * 960 + 1);
        let output = frames(1, 48_000, &input).concat();
        assert_eq!(output.len(), 4 * 960);
        for (input, output) in input.iter().zip(output) {
            assert_eq!((input * 32767.0).round() as i16, output);
        }
    }

    #[test]
    fn other_rates_keep_time_and_pitch() {
        for rate in [8_000, 16_000, 44_100, 88_200, 96_000] {
            // Two seconds and a bit, for whole frames.
            let output = frames(1, rate, &tone(rate, rate * 2 + 32));
            assert_eq!(output.len(), 100, "{rate}");
            assert!(output.iter().all(|frame| frame.len() == FRAME_SAMPLES));
            let expected = tone(48_000, 96_000);
            for (i, (got, want)) in output.concat().iter().zip(expected).enumerate() {
                let off = (f32::from(*got) / 32767.0 - want).abs();
                // Linear interpolation is coarse at 8 kHz: up to 1.5 % of full scale.
                assert!(off < 0.016, "{rate} Hz, sample {i}: {off}");
            }
        }
    }

    #[test]
    fn channels_are_averaged_and_loud_ones_limited() {
        let mixed = |left: f32, right: f32| frames(2, 48_000, &[left, right].repeat(961))[0][0];
        assert_eq!(mixed(0.5, -0.5), 0);
        assert_eq!(mixed(0.5, 0.0), 8192);
        assert_eq!(mixed(1.5, 1.5), 32767);
        assert_eq!(mixed(-1.5, -1.5), -32767);
    }

    #[test]
    fn whole_numbers_are_scaled() {
        let half = frames(1, 48_000, &[16384_i16; 961])[0][0];
        assert_eq!(half, 16384);
        let half = frames(1, 48_000, &[1_i32 << 30; 961])[0][0];
        assert_eq!(half, 16384);
    }

    #[test]
    fn an_unfinished_frame_waits_and_a_lost_receiver_is_fine() {
        assert!(frames(1, 48_000, &[0.0_f32; 960]).is_empty());
        let (sender, _) = unbounded_channel();
        Framer::new(1, 48_000, sender).push(&[0.0_f32; 2000]);
    }
}
