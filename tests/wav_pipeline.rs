//! Run the wake word and voice activity detection pipeline on WAV files.
//!
//! Wake word tests need the pre-trained `hey_livekit.onnx` model.
//! Download it with `just download-models`. Set `WAKEWORD_REQUIRE_MODELS=1`
//! to fail instead of skipping when the model is missing.

use std::path::{Path, PathBuf};

use wakeword::{
    detector::{Detector, WakeWordSpec, FRAME_LENGTH, SAMPLE_RATE},
    wav::read_wav_16k_mono,
};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn hey_livekit_model() -> Option<PathBuf> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("keywords/hey_livekit.onnx");
    if path.exists() {
        Some(path)
    } else if std::env::var_os("WAKEWORD_REQUIRE_MODELS").is_some() {
        panic!("Model {path:?} missing. Run `just download-models`");
    } else {
        eprintln!("Skipping wake word test: {path:?} missing. Run `just download-models`");
        None
    }
}

fn detector_with(model: PathBuf) -> Detector {
    Detector::new(&[WakeWordSpec {
        name: "hey livekit".to_owned(),
        path: model,
        threshold: 0.5,
    }])
    .unwrap()
}

#[test]
fn positive_clip_detects_wake_word_and_voice() {
    let Some(model) = hey_livekit_model() else {
        return;
    };
    let clip = read_wav_16k_mono(&fixture("positive.wav")).unwrap();
    let analysis = detector_with(model).process_clip(&clip).unwrap();

    assert_eq!(
        analysis.detections.len(),
        1,
        "expected exactly one detection, got {:?}",
        analysis.detections
    );
    let (time, hit) = &analysis.detections[0];
    assert_eq!(hit.name, "hey livekit");
    assert!(hit.score >= 0.5);
    let clip_secs = clip.len() as f32 / SAMPLE_RATE as f32;
    assert!(*time > 0.0 && *time <= clip_secs);

    let voiced = analysis
        .voice_probabilities
        .iter()
        .filter(|p| **p >= 0.5)
        .count();
    assert!(voiced > 0, "no voice detected in positive clip");
}

#[test]
fn negative_clip_has_no_wake_word() {
    let Some(model) = hey_livekit_model() else {
        return;
    };
    let clip = read_wav_16k_mono(&fixture("negative.wav")).unwrap();
    let analysis = detector_with(model).process_clip(&clip).unwrap();
    assert!(
        analysis.detections.is_empty(),
        "unexpected detections {:?}",
        analysis.detections
    );
}

#[test]
fn vad_detects_speech_in_recording() {
    // VAD has no external model so this always runs
    let mut detector = Detector::new(&[]).unwrap();
    let clip = read_wav_16k_mono(&fixture("positive.wav")).unwrap();
    let analysis = detector.process_clip(&clip).unwrap();
    assert_eq!(
        analysis.voice_probabilities.len(),
        clip.len().div_ceil(FRAME_LENGTH)
    );
    let max = analysis
        .voice_probabilities
        .iter()
        .copied()
        .fold(0.0, f32::max);
    assert!(max >= 0.5, "max voice probability {max}");
}

#[test]
fn vad_ignores_silence_and_noise() {
    let mut detector = Detector::new(&[]).unwrap();
    // deterministic low level white noise
    let mut state: u32 = 12345;
    let noise: Vec<i16> = (0..SAMPLE_RATE * 2)
        .map(|_| {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            ((state >> 16) as i16) / 64
        })
        .collect();
    let analysis = detector.process_clip(&noise).unwrap();
    let voiced = analysis
        .voice_probabilities
        .iter()
        .filter(|p| **p >= 0.5)
        .count();
    assert!(
        voiced * 10 < analysis.voice_probabilities.len(),
        "{voiced} of {} noise frames detected as voice",
        analysis.voice_probabilities.len()
    );
}
