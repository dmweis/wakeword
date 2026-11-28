use config::Config;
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
    let settings = if let Some(config) = config {
        info!("Using configuration from {:?}", config);
        Config::builder()
            .add_source(config::Environment::with_prefix("APP"))
            .add_source(config::File::with_name(
                config
                    .to_str()
                    .ok_or_else(|| anyhow::anyhow!("Failed to convert path"))?,
            ))
            .build()?
    } else {
        info!("Using dev configuration");
        Config::builder()
            .add_source(config::Environment::with_prefix("APP"))
            .add_source(config::File::with_name("config/settings"))
            .add_source(config::File::with_name("config/dev_settings"))
            .build()?
    };

    if settings.get_table("picovoice").is_ok() {
        if settings.get_table("wakeword").is_err() {
            anyhow::bail!(
                "The `picovoice` config section is no longer supported. \
                 Replace it with a `wakeword` section, see config/settings.yaml and the README"
            );
        }
        warn!("Ignoring obsolete `picovoice` config section");
    }

    Ok(settings.try_deserialize()?)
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
    /// Wake word used to dismiss active recording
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
}

fn default_wake_word_threshold() -> f32 {
    DEFAULT_WAKE_WORD_THRESHOLD
}

impl WakewordDetectorConfig {
    pub fn wake_word_specs(&self) -> Vec<WakeWordSpec> {
        let mut specs: Vec<_> = self
            .models
            .iter()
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
        Config::builder()
            .add_source(config::File::from_str(config, config::FileFormat::Yaml))
            .build()
            .unwrap()
            .try_deserialize::<WakewordConfig>()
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
        assert!(!specs.is_empty());
        for spec in specs {
            assert!(spec.path.starts_with("/var/lib/wakeword/models"));
        }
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
