//! Microphone capture using [cpal](https://docs.rs/cpal)
//!
//! Audio is delivered as mono 16 kHz `i16` frames of a fixed length.
//! When the input device can capture at 16 kHz directly that is used,
//! otherwise audio is captured at the device's default rate and resampled.
//! Multi-channel devices are reduced to their first channel
//! (on a ReSpeaker USB mic array channel 0 is the processed beamformed signal).

use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender},
        Arc,
    },
    time::Duration,
};

use anyhow::Context;
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    FromSample, Sample, SampleFormat, SizedSample, StreamConfig,
};
use resampler::{Attenuation, Latency, ResamplerFir};
use tracing::{info, warn};

use crate::detector::SAMPLE_RATE;

/// How long [`AudioRecorder::read`] waits for audio before giving up
const READ_TIMEOUT: Duration = Duration::from_secs(5);
/// Number of audio callback buffers that can be queued before audio is dropped
const CHANNEL_CAPACITY: usize = 128;

/// Which input device to record from
#[derive(Debug, Clone, Default)]
pub struct DeviceSelector {
    /// Index into the list printed by `--show-audio-devices`. Negative means default device.
    pub index: Option<i32>,
    /// Case-insensitive substring of the device name. Takes precedence over `index`.
    pub name: Option<String>,
}

/// List names of available input devices, in the order used by [`DeviceSelector::index`]
pub fn list_input_devices() -> anyhow::Result<Vec<String>> {
    let host = cpal::default_host();
    let devices = host
        .input_devices()
        .context("Failed to list input devices")?
        .map(|device| device.to_string())
        .collect();
    Ok(devices)
}

fn select_device(selector: &DeviceSelector) -> anyhow::Result<cpal::Device> {
    let host = cpal::default_host();
    if let Some(name) = &selector.name {
        let needle = name.to_lowercase();
        return host
            .input_devices()
            .context("Failed to list input devices")?
            .find(|device| device.to_string().to_lowercase().contains(&needle))
            .with_context(|| format!("No input device matching name {name:?}"));
    }
    match selector.index {
        Some(index) if index >= 0 => host
            .input_devices()
            .context("Failed to list input devices")?
            .nth(index as usize)
            .with_context(|| format!("No input device with index {index}")),
        _ => host
            .default_input_device()
            .context("No default input device available"),
    }
}

/// Lower is better
fn sample_format_rank(format: SampleFormat) -> u8 {
    match format {
        SampleFormat::I16 => 0,
        SampleFormat::F32 => 1,
        _ => 2,
    }
}

/// Prefer a config that can record at 16 kHz directly, with the fewest channels.
/// Fall back to the device default config and resample.
fn choose_config(device: &cpal::Device) -> anyhow::Result<(StreamConfig, SampleFormat)> {
    let direct = device
        .supported_input_configs()
        .context("Failed to query supported input configs")?
        .filter(|range| range.contains_rate(SAMPLE_RATE))
        .min_by_key(|range| (range.channels(), sample_format_rank(range.sample_format())));

    let supported = match direct {
        Some(range) => range.with_sample_rate(SAMPLE_RATE),
        None => device
            .default_input_config()
            .context("Failed to get default input config")?,
    };
    Ok((supported.config(), supported.sample_format()))
}

enum StreamMessage {
    Samples(Vec<f32>),
    Error(cpal::Error),
}

fn build_stream<T>(
    device: &cpal::Device,
    config: StreamConfig,
    sender: SyncSender<StreamMessage>,
    dropped_buffers: Arc<AtomicUsize>,
) -> anyhow::Result<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = config.channels.max(1) as usize;
    let error_sender = sender.clone();
    let stream = device
        .build_input_stream::<T, _, _>(
            config,
            move |data: &[T], _| {
                // keep first channel only
                let mono = data
                    .chunks(channels)
                    .map(|frame| f32::from_sample(frame[0]))
                    .collect();
                if sender.try_send(StreamMessage::Samples(mono)).is_err() {
                    dropped_buffers.fetch_add(1, Ordering::Relaxed);
                }
            },
            move |err| {
                _ = error_sender.try_send(StreamMessage::Error(err));
            },
            None,
        )
        .context("Failed to build input stream")?;
    Ok(stream)
}

fn to_resampler_rate(rate: u32) -> anyhow::Result<resampler::SampleRate> {
    use resampler::SampleRate;
    Ok(match rate {
        16000 => SampleRate::Hz16000,
        22050 => SampleRate::Hz22050,
        32000 => SampleRate::Hz32000,
        44100 => SampleRate::Hz44100,
        48000 => SampleRate::Hz48000,
        88200 => SampleRate::Hz88200,
        96000 => SampleRate::Hz96000,
        176400 => SampleRate::Hz176400,
        192000 => SampleRate::Hz192000,
        384000 => SampleRate::Hz384000,
        _ => anyhow::bail!("Unsupported input sample rate {rate} Hz"),
    })
}

/// Streaming mono resampler to 16 kHz
pub struct MonoResampler {
    fir: ResamplerFir,
    output_buffer: Vec<f32>,
}

impl MonoResampler {
    pub fn new(input_rate: u32) -> anyhow::Result<Self> {
        let fir = ResamplerFir::new(
            1,
            to_resampler_rate(input_rate)?,
            to_resampler_rate(SAMPLE_RATE)?,
            Latency::Sample64,
            Attenuation::Db90,
        );
        let output_buffer = vec![0.0; fir.buffer_size_output()];
        Ok(Self { fir, output_buffer })
    }

    pub fn process(&mut self, input: &[f32], output: &mut Vec<f32>) -> anyhow::Result<()> {
        let mut position = 0;
        while position < input.len() {
            let (consumed, produced) = self
                .fir
                .resample(&input[position..], &mut self.output_buffer)
                .map_err(|err| anyhow::anyhow!("Resampling failed: {err:?}"))?;
            output.extend_from_slice(&self.output_buffer[..produced]);
            position += consumed;
            if consumed == 0 && produced == 0 {
                break;
            }
        }
        Ok(())
    }
}

pub fn f32_to_i16(sample: f32) -> i16 {
    (sample * 32768.0).clamp(-32768.0, 32767.0) as i16
}

/// Records audio from an input device and returns fixed length mono 16 kHz frames
pub struct AudioRecorder {
    // stream stops when dropped
    _stream: cpal::Stream,
    receiver: Receiver<StreamMessage>,
    resampler: Option<MonoResampler>,
    resample_buffer: Vec<f32>,
    pending: VecDeque<i16>,
    frame_length: usize,
    dropped_buffers: Arc<AtomicUsize>,
}

impl AudioRecorder {
    pub fn new(selector: &DeviceSelector, frame_length: usize) -> anyhow::Result<Self> {
        let device = select_device(selector)?;
        info!("Using input device {}", device);

        let (config, sample_format) = choose_config(&device)?;
        info!(
            "Recording with {} channel(s) at {} Hz, format {:?}",
            config.channels, config.sample_rate, sample_format
        );

        let resampler = if config.sample_rate != SAMPLE_RATE {
            info!(
                "Resampling from {} Hz to {} Hz",
                config.sample_rate, SAMPLE_RATE
            );
            Some(MonoResampler::new(config.sample_rate)?)
        } else {
            None
        };

        let (sender, receiver) = sync_channel(CHANNEL_CAPACITY);
        let dropped_buffers = Arc::new(AtomicUsize::new(0));
        let dropped = dropped_buffers.clone();

        let stream = match sample_format {
            SampleFormat::I8 => build_stream::<i8>(&device, config, sender, dropped)?,
            SampleFormat::I16 => build_stream::<i16>(&device, config, sender, dropped)?,
            SampleFormat::I32 => build_stream::<i32>(&device, config, sender, dropped)?,
            SampleFormat::U8 => build_stream::<u8>(&device, config, sender, dropped)?,
            SampleFormat::U16 => build_stream::<u16>(&device, config, sender, dropped)?,
            SampleFormat::U32 => build_stream::<u32>(&device, config, sender, dropped)?,
            SampleFormat::F32 => build_stream::<f32>(&device, config, sender, dropped)?,
            SampleFormat::F64 => build_stream::<f64>(&device, config, sender, dropped)?,
            other => anyhow::bail!("Unsupported sample format {other:?}"),
        };
        stream.play().context("Failed to start input stream")?;

        Ok(Self {
            _stream: stream,
            receiver,
            resampler,
            resample_buffer: vec![],
            pending: VecDeque::new(),
            frame_length,
            dropped_buffers,
        })
    }

    /// Block until the next frame of `frame_length` samples is available
    pub fn read(&mut self) -> anyhow::Result<Vec<i16>> {
        while self.pending.len() < self.frame_length {
            match self.receiver.recv_timeout(READ_TIMEOUT) {
                Ok(StreamMessage::Samples(samples)) => {
                    if let Some(resampler) = &mut self.resampler {
                        self.resample_buffer.clear();
                        resampler.process(&samples, &mut self.resample_buffer)?;
                        self.pending
                            .extend(self.resample_buffer.iter().copied().map(f32_to_i16));
                    } else {
                        self.pending.extend(samples.into_iter().map(f32_to_i16));
                    }
                }
                Ok(StreamMessage::Error(err)) => {
                    if err.kind() == cpal::ErrorKind::Xrun {
                        warn!("Audio input overrun: {}", err);
                    } else {
                        anyhow::bail!("Audio input stream failed: {}", err);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    anyhow::bail!("No audio received from input device in {:?}", READ_TIMEOUT)
                }
                Err(RecvTimeoutError::Disconnected) => anyhow::bail!("Audio input stream closed"),
            }
        }

        let dropped = self.dropped_buffers.swap(0, Ordering::Relaxed);
        if dropped > 0 {
            warn!(
                "Dropped {} audio buffers because processing fell behind",
                dropped
            );
        }

        Ok(self.pending.drain(..self.frame_length).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f32_to_i16_clamps() {
        assert_eq!(f32_to_i16(0.0), 0);
        assert_eq!(f32_to_i16(1.0), i16::MAX);
        assert_eq!(f32_to_i16(-1.0), i16::MIN);
        assert_eq!(f32_to_i16(2.0), i16::MAX);
        assert_eq!(f32_to_i16(f32::from_sample(1234_i16)), 1234);
    }

    #[test]
    fn resampler_output_length() {
        let mut resampler = MonoResampler::new(48000).unwrap();
        let input = vec![0.0; 48000];
        let mut output = vec![];
        resampler.process(&input, &mut output).unwrap();
        // FIR latency holds back a few samples
        assert!((15800..=16000).contains(&output.len()), "{}", output.len());
    }

    #[test]
    fn unsupported_rate_rejected() {
        assert!(MonoResampler::new(12345).is_err());
    }
}
