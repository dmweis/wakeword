//! Load WAV files as 16 kHz mono audio for the detection pipeline

use std::path::Path;

use anyhow::Context;

use crate::{
    audio::{f32_to_i16, MonoResampler},
    detector::SAMPLE_RATE,
};

/// Read a WAV file and convert it to 16 kHz mono `i16` samples.
/// Multi-channel files are reduced to their first channel.
pub fn read_wav_16k_mono(path: &Path) -> anyhow::Result<Vec<i16>> {
    let mut reader =
        hound::WavReader::open(path).with_context(|| format!("Failed to open {path:?}"))?;
    let spec = reader.spec();
    let channels = spec.channels.max(1) as usize;

    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader
            .samples::<f32>()
            .collect::<Result<_, _>>()
            .context("Failed to read samples")?,
        hound::SampleFormat::Int => {
            let scale = (1_i64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|sample| sample.map(|sample| sample as f32 / scale))
                .collect::<Result<_, _>>()
                .context("Failed to read samples")?
        }
    };

    let mono: Vec<f32> = samples.chunks(channels).map(|frame| frame[0]).collect();

    let mono = if spec.sample_rate == SAMPLE_RATE {
        mono
    } else {
        let mut resampler = MonoResampler::new(spec.sample_rate)?;
        let mut output = Vec::with_capacity(mono.len());
        resampler.process(&mono, &mut output)?;
        output
    };

    Ok(mono.into_iter().map(f32_to_i16).collect())
}
