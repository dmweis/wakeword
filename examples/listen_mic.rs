//! Run local wake word detection on a live microphone and print hits with their scores.

use std::{path::PathBuf, time::Instant};

use clap::Parser;
use wakeword::{
    audio::{list_input_devices, AudioRecorder, DeviceSelector},
    detector::{Detector, WakeWordSpec, DEFAULT_WAKE_WORD_THRESHOLD, FRAME_LENGTH},
};

#[derive(Parser)]
#[command(about = "Listen for wake words locally without recording audio to disk")]
struct Args {
    /// Standard LiveKit streaming ONNX model
    #[arg(long, required_unless_present = "list_devices")]
    model: Option<PathBuf>,

    /// Wake word name to display (defaults to the model filename stem)
    #[arg(long)]
    name: Option<String>,

    /// Minimum detection score
    #[arg(long, default_value_t = DEFAULT_WAKE_WORD_THRESHOLD)]
    threshold: f32,

    /// Use a microphone whose name contains this text (case-insensitive)
    #[arg(long)]
    device: Option<String>,

    /// List available microphones and exit
    #[arg(long)]
    list_devices: bool,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    if args.list_devices {
        for device in list_input_devices()? {
            println!("{device}");
        }
        return Ok(());
    }

    let path = args.model.expect("clap requires a model when listening");
    let name = args.name.unwrap_or_else(|| {
        path.file_stem()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned()
    });
    let mut detector = Detector::new(&[WakeWordSpec {
        name: name.clone(),
        path,
        threshold: args.threshold,
    }])?;
    let selector = DeviceSelector {
        index: None,
        name: args.device,
    };
    let mut recorder = AudioRecorder::new(&selector, FRAME_LENGTH)?;

    println!(
        "Listening for {name:?} at threshold {:.2}. Press Ctrl-C to stop.",
        args.threshold
    );
    let start = Instant::now();
    loop {
        let frame = recorder.read()?;
        if let Some(hit) = detector.process(&frame)?.wake_word {
            println!(
                "{:7.3}s wake word {:?} score {:.3}",
                start.elapsed().as_secs_f64(),
                hit.name,
                hit.score
            );
        }
    }
}
