//! Audio capture and wake word / voice activity detection used by the `wakeword` binary.
//!
//! Exposed as a library so the detection pipeline can be run on WAV files
//! (see `examples/process_wav.rs` and `tests/wav_pipeline.rs`).

pub mod audio;
pub mod detector;
pub mod wav;
