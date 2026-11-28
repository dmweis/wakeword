//! Wake word and voice activity detection on 16 kHz mono audio
//!
//! Wake words are detected with [livekit-wakeword](https://docs.rs/livekit-wakeword)
//! streaming ONNX models (run with the pure Rust `ort-tract` backend).
//! Voice activity is detected with [earshot](https://docs.rs/earshot).

use std::{collections::HashMap, path::PathBuf};

use anyhow::Context;
use livekit_wakeword::WakeWordModel;
use tracing::info;

/// Sample rate all audio is processed at
pub const SAMPLE_RATE: u32 = 16_000;
/// Samples per frame fed through the pipeline (32 ms).
/// Same frame length Porcupine and Cobra used, so telemetry is published at the same rate.
pub const FRAME_LENGTH: usize = 512;
/// Earshot processes exactly 256 samples (16 ms) at a time
const VAD_FRAME_LENGTH: usize = 256;

/// Default wake word detection threshold.
/// livekit-wakeword models are calibrated to about 0.5 false alarms per hour at this value.
pub const DEFAULT_WAKE_WORD_THRESHOLD: f32 = 0.5;

/// A wake word model to load
#[derive(Debug, Clone)]
pub struct WakeWordSpec {
    /// Name reported on detection. Used as the `wake_word` field in published messages.
    pub name: String,
    /// Path to a livekit-wakeword streaming `.onnx` model
    pub path: PathBuf,
    /// Score at or above which the wake word counts as detected (0.0 to 1.0)
    pub threshold: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WakeWordHit {
    pub name: String,
    pub score: f32,
}

#[derive(Debug, Clone)]
pub struct FrameAnalysis {
    /// Wake word detected in this frame, if any
    pub wake_word: Option<WakeWordHit>,
    /// Voice probability for this frame from 0.0 to 1.0
    pub voice_probability: f32,
}

pub struct Detector {
    wake_words: WakeWordModel,
    thresholds: HashMap<String, f32>,
    vad: Box<earshot::Detector>,
}

impl Detector {
    pub fn new(wake_words: &[WakeWordSpec]) -> anyhow::Result<Self> {
        let mut model = WakeWordModel::new(&[] as &[PathBuf], SAMPLE_RATE)
            .context("Failed to create wake word model")?;
        let mut thresholds = HashMap::new();

        for spec in wake_words {
            anyhow::ensure!(
                spec.threshold > 0.0 && spec.threshold <= 1.0,
                "Threshold for wake word {:?} must be in (0.0, 1.0], got {}",
                spec.name,
                spec.threshold
            );
            info!(
                "Loading wake word {:?} from {:?} with threshold {}",
                spec.name, spec.path, spec.threshold
            );
            model
                .load_model(&spec.path, Some(&spec.name))
                .with_context(|| {
                    format!(
                        "Failed to load wake word model {:?} from {:?}",
                        spec.name, spec.path
                    )
                })?;
            thresholds.insert(spec.name.clone(), spec.threshold);
        }

        Ok(Self {
            wake_words: model,
            thresholds,
            vad: earshot::Detector::default_boxed(),
        })
    }

    /// Process one frame of 16 kHz mono audio.
    ///
    /// The frame length must be a multiple of 256 samples. [`FRAME_LENGTH`] is used by the listener.
    pub fn process(&mut self, frame: &[i16]) -> anyhow::Result<FrameAnalysis> {
        anyhow::ensure!(
            frame.len().is_multiple_of(VAD_FRAME_LENGTH),
            "Frame length {} is not a multiple of {}",
            frame.len(),
            VAD_FRAME_LENGTH
        );

        let scores = self
            .wake_words
            .predict(frame)
            .context("Wake word detection failed")?;

        let wake_word = scores
            .into_iter()
            .filter(|(name, score)| {
                *score
                    >= self
                        .thresholds
                        .get(name)
                        .copied()
                        .unwrap_or(DEFAULT_WAKE_WORD_THRESHOLD)
            })
            .max_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(name, score)| WakeWordHit { name, score });

        if wake_word.is_some() {
            // Start from a fresh state so one utterance is reported once
            self.wake_words
                .reset()
                .context("Failed to reset wake word model")?;
        }

        // Highest probability of the 16 ms sub frames
        let voice_probability = frame
            .as_chunks::<VAD_FRAME_LENGTH>()
            .0
            .iter()
            .map(|chunk| self.vad.predict_i16(chunk))
            .fold(0.0, f32::max);

        Ok(FrameAnalysis {
            wake_word,
            voice_probability,
        })
    }
}

/// Summary of running the pipeline over a whole clip
#[derive(Debug, Clone, Default)]
pub struct ClipAnalysis {
    /// Detected wake words with the time in seconds of the frame they were detected in
    pub detections: Vec<(f32, WakeWordHit)>,
    /// Per frame voice probability
    pub voice_probabilities: Vec<f32>,
}

impl Detector {
    /// Run the pipeline over a clip of 16 kHz mono audio, frame by frame like the listener does.
    /// The final partial frame is zero padded.
    pub fn process_clip(&mut self, clip: &[i16]) -> anyhow::Result<ClipAnalysis> {
        let mut analysis = ClipAnalysis::default();
        for (index, chunk) in clip.chunks(FRAME_LENGTH).enumerate() {
            let mut frame = chunk.to_vec();
            frame.resize(FRAME_LENGTH, 0);
            let result = self.process(&frame)?;
            if let Some(hit) = result.wake_word {
                let time = (index * FRAME_LENGTH) as f32 / SAMPLE_RATE as f32;
                analysis.detections.push((time, hit));
            }
            analysis.voice_probabilities.push(result.voice_probability);
        }
        Ok(analysis)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_has_low_voice_probability() {
        let mut detector = Detector::new(&[]).unwrap();
        let silence = vec![0_i16; SAMPLE_RATE as usize];
        let analysis = detector.process_clip(&silence).unwrap();
        assert!(analysis.detections.is_empty());
        assert!(analysis.voice_probabilities.iter().all(|p| *p < 0.5));
    }

    #[test]
    fn rejects_bad_frame_length() {
        let mut detector = Detector::new(&[]).unwrap();
        assert!(detector.process(&[0; 100]).is_err());
    }

    #[test]
    fn missing_model_is_error() {
        let spec = WakeWordSpec {
            name: "missing".to_owned(),
            path: PathBuf::from("does/not/exist.onnx"),
            threshold: 0.5,
        };
        assert!(Detector::new(&[spec]).is_err());
    }

    #[test]
    fn invalid_threshold_is_error() {
        let spec = WakeWordSpec {
            name: "bad".to_owned(),
            path: PathBuf::from("does/not/exist.onnx"),
            threshold: 0.0,
        };
        assert!(Detector::new(&[spec]).is_err());
    }
}
