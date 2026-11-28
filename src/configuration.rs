use config::{
    builder::{ConfigBuilder, DefaultState},
    Config, Source,
};
use serde::Deserialize;
use std::{collections::HashMap, path::PathBuf};
use tracing::*;
use wakeword::{
    audio::DeviceSelector,
    detector::{WakeWordSpec, DEFAULT_WAKE_WORD_THRESHOLD},
};
use zenoh::Config as ZenohConfig;

use crate::WakewordError;

/// Use default config if no path is provided
pub fn get_configuration(config: &Option<PathBuf>) -> anyhow::Result<WakewordConfig> {
    let files = if let Some(config) = config {
        info!("Using configuration from {:?}", config);
        vec![config::File::from(config.as_path())]
    } else {
        info!("Using dev configuration");
        vec![
            config::File::with_name("config/settings"),
            config::File::with_name("config/dev_settings"),
        ]
    };
    let builder = Config::builder().add_source(config::Environment::with_prefix("APP"));
    load_configuration(builder, &files)
}

fn load_configuration(
    mut builder: ConfigBuilder<DefaultState>,
    files: &[impl Source],
) -> anyhow::Result<WakewordConfig> {
    // The config crate lowercases map keys during merges. Keep the original model
    // names from each file for Zenoh messages and system prompt lookup.
    let mut model_names = HashMap::new();
    for file in files {
        let mut source = Config::default();
        source.cache = file.collect()?.into();
        if let Ok(models) = source.get_table("wakeword.models") {
            model_names.extend(models.into_keys().map(|name| (name.to_lowercase(), name)));
        }
        builder = builder.add_source(source);
    }
    let settings = builder.build()?;

    if settings.get_table("picovoice").is_ok() {
        if settings.get_table("wakeword").is_err() {
            anyhow::bail!(
                "The `picovoice` config section is no longer supported. \
                 Replace it with a `wakeword` section, see config/settings.yaml and the README"
            );
        }
        warn!("Ignoring obsolete `picovoice` config section");
    }

    let mut settings: WakewordConfig = settings.try_deserialize()?;
    for (normalized, name) in model_names {
        if normalized == name {
            continue;
        }
        if let Some(model) = settings.wakeword.models.remove(&normalized) {
            settings.wakeword.models.insert(name.clone(), model);
        }
        if let Some(prompt) = settings.app.system_prompts.remove(&normalized) {
            settings.app.system_prompts.insert(name, prompt);
        }
    }
    Ok(settings)
}

#[derive(Deserialize, Debug, Clone)]
pub struct WakewordConfig {
    pub app: AppConfig,
    pub wakeword: WakewordDetectorConfig,
    pub openai: WakeWordOpenaiConfig,
    #[serde(default)]
    pub zenoh: WakewordZenohConfig,
}

#[derive(Deserialize, Debug, Clone)]
pub struct AppConfig {
    pub zenoh_prefix: String,
    #[serde(default)]
    pub system_prompts: HashMap<String, String>,
    #[serde(default)]
    pub enable_respeaker_integration: bool,
}

// zenoh topic
const VOICE_PROBABILITY_TOPIC: &str = "telemetry/voice_probability";
const VOICE_PROBABILITY_PRETTY_PRINT_TOPIC: &str = "telemetry/voice_probability_pretty_print";
const WAKE_WORD_DETECTION_TOPIC: &str = "event/wake_word_detection";
const WAKE_WORD_RECORDING_STARTED_TOPIC: &str = "event/recording_started";
const WAKE_WORD_RECORDING_END_TOPIC: &str = "event/wake_word_detection_end";
const WAKE_WORD_RECORDING_AUDIO_WAV_FILE: &str = "event/wake_word_audio_wav";
const TRANSCRIPT_TOPIC: &str = "event/transcript";
const PRIVACY_MODE_TOPIC: &str = "control/privacy_mode";

impl AppConfig {
    pub fn get_voice_probability_topic(&self) -> String {
        format!("{}/{}", self.zenoh_prefix, VOICE_PROBABILITY_TOPIC)
    }

    pub fn get_voice_probability_pretty_print_topic(&self) -> String {
        format!(
            "{}/{}",
            self.zenoh_prefix, VOICE_PROBABILITY_PRETTY_PRINT_TOPIC
        )
    }

    pub fn get_wake_word_detected_topic(&self) -> String {
        format!("{}/{}", self.zenoh_prefix, WAKE_WORD_DETECTION_TOPIC)
    }

    pub fn get_wake_word_recording_started_topic(&self) -> String {
        format!(
            "{}/{}",
            self.zenoh_prefix, WAKE_WORD_RECORDING_STARTED_TOPIC
        )
    }

    pub fn get_wake_word_recording_end_topic(&self) -> String {
        format!("{}/{}", self.zenoh_prefix, WAKE_WORD_RECORDING_END_TOPIC)
    }

    pub fn get_wake_word_audio_recording_wav_topic(&self) -> String {
        format!(
            "{}/{}",
            self.zenoh_prefix, WAKE_WORD_RECORDING_AUDIO_WAV_FILE
        )
    }

    pub fn get_transcript_topic(&self) -> String {
        format!("{}/{}", self.zenoh_prefix, TRANSCRIPT_TOPIC)
    }

    pub fn get_privacy_mode_topic(&self) -> String {
        format!("{}/{}", self.zenoh_prefix, PRIVACY_MODE_TOPIC)
    }
}

#[derive(Deserialize, Debug, Clone)]
pub struct WakewordDetectorConfig {
    /// Wake word models keyed by wake word name.
    /// The name is published as `wake_word` in zenoh messages and used to look up system prompts.
    pub models: HashMap<String, WakeWordModelConfig>,
    /// Input device index as listed by `--show-audio-devices`. Unset or negative uses the default device.
    #[serde(default)]
    pub audio_device_index: Option<i32>,
    /// Case-insensitive substring of the input device name. Takes precedence over `audio_device_index`.
    #[serde(default)]
    pub audio_device_name: Option<String>,
    /// Wake word used to dismiss active recording, if the corresponding model is enabled.
    #[serde(default)]
    pub dismiss_keyword: Option<String>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct WakeWordModelConfig {
    /// Path to a livekit-wakeword streaming `.onnx` model
    pub path: PathBuf,
    /// Detection threshold from 0.0 to 1.0. Higher means fewer false detections.
    #[serde(default = "default_wake_word_threshold")]
    pub threshold: f32,
    /// Skip this model entirely when disabled, including loading its file.
    #[serde(default = "default_model_enabled")]
    pub enabled: bool,
}

fn default_wake_word_threshold() -> f32 {
    DEFAULT_WAKE_WORD_THRESHOLD
}

fn default_model_enabled() -> bool {
    true
}

impl WakewordDetectorConfig {
    pub fn wake_word_specs(&self) -> Vec<WakeWordSpec> {
        let mut specs: Vec<_> = self
            .models
            .iter()
            .filter(|(_, model)| model.enabled)
            .map(|(name, model)| WakeWordSpec {
                name: name.clone(),
                path: model.path.clone(),
                threshold: model.threshold,
            })
            .collect();
        // stable order for logs
        specs.sort_by(|a, b| a.name.cmp(&b.name));
        specs
    }

    pub fn active_dismiss_keyword(&self) -> Option<&str> {
        let requested = self.dismiss_keyword.as_ref()?.to_lowercase();
        self.models
            .iter()
            .find(|(name, model)| model.enabled && name.to_lowercase() == requested)
            .map(|(name, _)| name.as_str())
    }

    pub fn device_selector(&self) -> DeviceSelector {
        DeviceSelector {
            index: self.audio_device_index,
            name: self.audio_device_name.clone(),
        }
    }
}

#[derive(Deserialize, Debug, Clone)]
pub struct WakeWordOpenaiConfig {
    pub api_key: String,
}

#[derive(Deserialize, Debug, Clone, Default)]
pub struct WakewordZenohConfig {
    /// Zenoh endpoints to connect to, e.g. `tcp/192.168.1.2:7447`
    #[serde(default)]
    pub connect: Vec<String>,
    /// Zenoh endpoints to listen on, e.g. `tcp/0.0.0.0:7447`
    #[serde(default)]
    pub listen: Vec<String>,
    #[serde(default)]
    pub config_path: Option<String>,
}

impl WakewordZenohConfig {
    pub fn get_zenoh_config(&self) -> anyhow::Result<ZenohConfig> {
        let mut config = if let Some(conf_file) = &self.config_path {
            ZenohConfig::from_file(conf_file).map_err(WakewordError::ZenohError)?
        } else {
            ZenohConfig::default()
        };
        if !self.connect.is_empty() {
            config
                .insert_json5("connect/endpoints", &serde_json::to_string(&self.connect)?)
                .map_err(WakewordError::ZenohError)?;
        }
        if !self.listen.is_empty() {
            config
                .insert_json5("listen/endpoints", &serde_json::to_string(&self.listen)?)
                .map_err(WakewordError::ZenohError)?;
        }
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static DEFAULT_CONFIG: &str = include_str!("../config/settings.yaml");
    static PROD_CONFIG: &str = include_str!("../config/prod_settings.yaml");

    fn parse(config: &str) -> WakewordConfig {
        load_configuration(
            Config::builder(),
            &[config::File::from_str(config, config::FileFormat::Yaml)],
        )
        .unwrap()
    }

    #[test]
    fn test_config() {
        let config = parse(DEFAULT_CONFIG);
        let specs = config.wakeword.wake_word_specs();
        assert!(!specs.is_empty());
        for spec in specs {
            assert!(config.app.system_prompts.contains_key(&spec.name));
        }
    }

    #[test]
    fn test_prod_config() {
        let config = parse(PROD_CONFIG);
        let specs = config.wakeword.wake_word_specs();
        assert_eq!(specs.len(), 2);
        assert_eq!(specs[0].name, "Hey Hopper");
        assert_eq!(
            specs[0].path,
            PathBuf::from("/var/lib/wakeword/models/hey_hopper.onnx")
        );
        assert_eq!(specs[1].name, "hey jarvis");
        for spec in &specs {
            assert!(config.app.system_prompts.contains_key(&spec.name));
        }
        assert_eq!(config.wakeword.active_dismiss_keyword(), None);
    }

    #[test]
    fn disabled_optional_models_are_skipped_even_with_missing_files() {
        let base = config::File::from_str(
            r#"
app:
  zenoh_prefix: wakeword
wakeword:
  dismiss_keyword: dismiss
  models:
    "Hopper Stop":
      path: missing/hopper_stop.onnx
    Dismiss:
      path: missing/dismiss.onnx
openai:
  api_key: API_KEY
"#,
            config::FileFormat::Yaml,
        );
        let overrides = config::File::from_str(
            r#"
wakeword:
  models:
    "Hopper Stop":
      enabled: false
    Dismiss:
      enabled: false
"#,
            config::FileFormat::Yaml,
        );
        let config = load_configuration(Config::builder(), &[base, overrides]).unwrap();
        let specs = config.wakeword.wake_word_specs();
        assert!(specs.is_empty());
        assert!(wakeword::detector::Detector::new(&specs).is_ok());
        assert_eq!(config.wakeword.active_dismiss_keyword(), None);
    }

    #[test]
    fn dismiss_keyword_uses_the_enabled_model_name() {
        let config = parse(
            r#"
app:
  zenoh_prefix: wakeword
wakeword:
  dismiss_keyword: dismiss
  models:
    Dismiss:
      path: dismiss.onnx
openai:
  api_key: API_KEY
"#,
        );
        assert_eq!(config.wakeword.active_dismiss_keyword(), Some("Dismiss"));
        assert_eq!(config.wakeword.wake_word_specs()[0].name, "Dismiss");
    }

    #[test]
    fn test_threshold_default() {
        let config = parse(
            r#"
app:
  zenoh_prefix: "wakeword"
wakeword:
  models:
    "hey jarvis":
      path: "keywords/hey_jarvis.onnx"
openai:
  api_key: "API_KEY"
"#,
        );
        let specs = config.wakeword.wake_word_specs();
        assert_eq!(specs[0].threshold, DEFAULT_WAKE_WORD_THRESHOLD);
        assert_eq!(config.wakeword.audio_device_index, None);
    }

    #[test]
    fn test_zenoh_endpoints_applied() {
        let zenoh = WakewordZenohConfig {
            connect: vec!["tcp/127.0.0.1:7447".to_owned()],
            listen: vec!["tcp/0.0.0.0:7447".to_owned(), "udp/0.0.0.0:7448".to_owned()],
            config_path: None,
        };
        let config = zenoh.get_zenoh_config().unwrap();
        assert_eq!(
            config.get_json("connect/endpoints").unwrap(),
            r#"["tcp/127.0.0.1:7447"]"#
        );
        assert_eq!(
            config.get_json("listen/endpoints").unwrap(),
            r#"["tcp/0.0.0.0:7447","udp/0.0.0.0:7448"]"#
        );
    }

    #[test]
    fn test_invalid_zenoh_endpoint_rejected() {
        let zenoh = WakewordZenohConfig {
            connect: vec!["not an endpoint".to_owned()],
            ..Default::default()
        };
        assert!(zenoh.get_zenoh_config().is_err());
    }
}
