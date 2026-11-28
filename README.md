# Wakeword

Listens for wake words, records what is said after them, transcribes it with OpenAI Whisper
and publishes events, telemetry and transcripts over [Zenoh](https://zenoh.io/).

It provides the "Hey Hopper" wake word for [Hopper Rust](https://github.com/dmweis/hopper_rust), whose voice assistant listens to these transcripts.

Everything except transcription runs locally with open-source components:

- Wake word detection: [livekit-wakeword](https://github.com/livekit/livekit-wakeword) streaming ONNX models,
  run with pure Rust inference ([ort-tract](https://crates.io/crates/ort-tract)). No native libraries or access keys.
- Voice activity detection: [earshot](https://github.com/pykeio/earshot), pure Rust.
- Microphone capture: [cpal](https://github.com/RustAudio/cpal) (ALSA on Linux, needs `libasound2`).

Get an OpenAI API key from <https://platform.openai.com/api-keys>

## Quick start

```sh
# download the pre-trained "hey jarvis" and "hey livekit" models into keywords/
make download-models

# list input devices
cargo run --release -- --show-audio-devices

# run with config/settings.yaml (plus config/dev_settings.yaml if present)
cargo run --release
```

Building on Linux needs `libasound2-dev` (and a C compiler) installed.

## Configuration

Wake words are configured in the `wakeword` section. Each entry maps the wake word name
(published as `wake_word` in Zenoh messages and used to look up `app.system_prompts`) to a model:

```yaml
wakeword:
  # index from --show-audio-devices, unset or -1 for the default device
  audio_device_index: -1
  # or pick a device by (case-insensitive) name substring, takes precedence over the index
  # audio_device_name: "ReSpeaker"
  models:
    "hey jarvis":
      path: "keywords/hey_jarvis.onnx"
      threshold: 0.5 # 0.0 - 1.0, raise it if you get false detections
  # optional, needs a model with the same name
  # dismiss_keyword: "dismiss"
```

The packaged deb includes `hey_jarvis.onnx` and `hey_hopper.onnx` in `/var/lib/wakeword/models/`.
The packaged configuration enables both. To disable a trigger such as `Hopper Stop` or `dismiss`,
omit its `models` entry or set `enabled: false` on that entry. Disabled models are skipped even
when their files are missing. `dismiss_keyword` applies only when its matching model is enabled.

### Migrating from Picovoice

Picovoice ended its free tier, so Porcupine, Cobra and PvRecorder were replaced.

- Replace the `picovoice` config section with `wakeword` (see above). The app refuses to start with only a `picovoice` section.
- `access_key`, `keywords`, `keyword_paths`, `sensitivities`, `model_path`, `cobra_lib_path`,
  `porcupine_lib_path` and `recorder_lib_path` are gone. No Picovoice libraries are bundled anymore.
- Porcupine `.ppn` keyword files do not work with livekit-wakeword. Train new models for custom wake words (see below).
- Per wake word `threshold` replaces the positional `sensitivities` list. Note the direction: a higher
  Porcupine sensitivity meant *more* detections, a higher livekit-wakeword threshold means *fewer*.
- `audio_device_index` now indexes cpal devices, which may be ordered differently from PvRecorder devices.
  Check `--show-audio-devices`, or use `audio_device_name`.
- `telemetry/voice_probability` keeps the same schema (`probability` from 0.0 to 1.0, published every 32 ms)
  but now comes from Earshot instead of Cobra. 0.5 is still the speech threshold but values are not
  directly comparable to Cobra's.

## Training a custom wake word

Use the [livekit-wakeword](https://github.com/livekit/livekit-wakeword#train-a-wake-word) Python toolkit.
It generates synthetic training speech with LiveKit Inference TTS, so you need a
[LiveKit Cloud](https://cloud.livekit.io) project, [uv](https://docs.astral.sh/uv/) and a CUDA GPU or Apple silicon Mac.

```sh
# LiveKit credentials (LIVEKIT_URL, LIVEKIT_API_KEY, LIVEKIT_API_SECRET)
lk cloud auth
lk app env -w
set -a && source .env.local && set +a

uv tool install --python 3.13 "livekit-wakeword[train]"

# in an empty folder
livekit-wakeword setup --wakeword "hey hopper" --eval
livekit-wakeword train --wakeword "hey hopper" --type standard   # -> hey_hopper.onnx
livekit-wakeword eval --wakeword "hey hopper"
```

Copy the `.onnx` model to `keywords/` (or `/var/lib/wakeword/models/` on the target), add it under
`wakeword.models` and add a matching entry in `app.system_prompts`.
Only standard (`.onnx`) v2 models work. Micro `.tflite` models and old openWakeWord v1 models are not supported.

To try a model on a recording without a microphone:

```sh
cargo run --release --example process_wav -- --model keywords/hey_hopper.onnx recording.wav
```

To test the model live, run the detector-only example. It prints each hit and its score without
saving or uploading microphone audio. Use `--list-devices` to find a device name for `--device`.

```sh
cargo run --release --example listen_mic -- --model keywords/hey_hopper.onnx --name "Hey Hopper" --threshold 0.5
```

## Testing

```sh
make test  # downloads models, then runs cargo test including the WAV pipeline tests
```

`tests/wav_pipeline.rs` runs wake word and voice activity detection on the WAV files in `tests/fixtures/`.
The wake word tests are skipped when `keywords/hey_livekit.onnx` is missing, unless `WAKEWORD_REQUIRE_MODELS=1` is set.

## Zenoh

Uses zenoh 1.x. Key expressions and payloads are unchanged from earlier versions, but the zenoh 1.x
wire protocol is not compatible with zenoh 0.x, so subscribers and routers must also run zenoh >= 1.0.

`z_sub --key "wakeword/telemetry/voice_probability_pretty_print"`  

`z_sub --key "wakeword/event/**"`  

`z_put -k wakeword/control/privacy_mode -v '{ "privacy_mode": false }'`  

## Docs for used libraries

[livekit-wakeword](https://docs.rs/livekit-wakeword)  
[earshot](https://docs.rs/earshot)  
[cpal](https://docs.rs/cpal)  
[zenoh](https://docs.rs/zenoh)  

## Installation

Install Git LFS and run `git lfs pull` before building a Debian package to fetch the Hey Hopper model.

```sh
make build-deb && make install   # build on the target
make build-docker                # or cross build the aarch64 deb in docker (Raspberry Pi)
```

For an existing installation with a locally edited `/etc/wakeword/settings.yaml`, merge the new
model and prompt entries from `config/prod_settings.yaml` into the robot's settings.
