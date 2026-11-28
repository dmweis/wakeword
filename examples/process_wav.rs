//! Run the wake word and voice activity detection pipeline on a WAV file, without a microphone.
//!
//! ```sh
//! just download-models
//! cargo run --release --example process_wav -- --model keywords/hey_livekit.onnx tests/fixtures/positive.wav
//! ```

use std::path::PathBuf;

use clap::Parser;
use wakeword::{
    detector::{Detector, WakeWordSpec, DEFAULT_WAKE_WORD_THRESHOLD, FRAME_LENGTH, SAMPLE_RATE},
    wav::read_wav_16k_mono,
};

#[derive(Parser)]
#[command(author, version)]
struct Args {
    /// WAV file to process. Any sample rate supported by the resampler, first channel is used.
    wav: PathBuf,

    /// livekit-wakeword `.onnx` model. Can be repeated. Wake word name is the file stem.
    #[arg(long)]
    model: Vec<PathBuf>,

    /// Wake word detection threshold
    #[arg(long, default_value_t = DEFAULT_WAKE_WORD_THRESHOLD)]
    threshold: f32,

    /// Voice probability threshold used for the voice activity summary
    #[arg(long, default_value_t = 0.5)]
    voice_threshold: f32,

    /// Print voice probability for every frame
    #[arg(long)]
    verbose: bool,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();

    let specs: Vec<_> = args
        .model
        .iter()
        .map(|path| WakeWordSpec {
            name: path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
            path: path.clone(),
            threshold: args.threshold,
        })
        .collect();

    let mut detector = Detector::new(&specs)?;
    let clip = read_wav_16k_mono(&args.wav)?;
    let start = std::time::Instant::now();
    let analysis = detector.process_clip(&clip)?;
    let elapsed = start.elapsed();

    let frame_secs = FRAME_LENGTH as f32 / SAMPLE_RATE as f32;
    let clip_secs = clip.len() as f32 / SAMPLE_RATE as f32;

    if args.verbose {
        for (index, probability) in analysis.voice_probabilities.iter().enumerate() {
            println!(
                "{:7.3}s voice {:.3}",
                index as f32 * frame_secs,
                probability
            );
        }
    }

    println!(
        "Processed {:.2}s of audio in {:.1} ms ({:.0}x real time)",
        clip_secs,
        elapsed.as_secs_f64() * 1000.0,
        clip_secs as f64 / elapsed.as_secs_f64()
    );

    if specs.is_empty() {
        println!("No wake word models given, only running voice activity detection");
    } else if analysis.detections.is_empty() {
        println!("No wake word detected");
    }
    for (time, hit) in &analysis.detections {
        println!(
            "{:7.3}s wake word {:?} score {:.3}",
            time, hit.name, hit.score
        );
    }

    // voice segments
    let mut segment_start = None;
    for (index, probability) in analysis.voice_probabilities.iter().enumerate() {
        let time = index as f32 * frame_secs;
        match (segment_start, *probability >= args.voice_threshold) {
            (None, true) => segment_start = Some(time),
            (Some(start), false) => {
                println!("{start:7.3}s - {time:7.3}s voice");
                segment_start = None;
            }
            _ => (),
        }
    }
    if let Some(start) = segment_start {
        println!("{start:7.3}s - {clip_secs:7.3}s voice");
    }

    Ok(())
}
