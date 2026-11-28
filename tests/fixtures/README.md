# Test fixtures

Copied from the [livekit-wakeword](https://github.com/livekit/rust-sdks/tree/main/livekit-wakeword/tests/fixtures)
crate tests. Copyright LiveKit, Inc., licensed under the Apache License, Version 2.0.

- `positive.wav`: 16 kHz mono recording of someone saying "Hey LiveKit"
- `negative.wav`: 16 kHz mono recording without the wake word

The wake word tests use the pre-trained `hey_livekit.onnx` model, downloaded with
`make download-models` (or `scripts/download_models`).
