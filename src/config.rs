use std::fs;
use std::path::Path;

use schemars::JsonSchema;
use schemars::generate::SchemaSettings;
use serde::Deserialize;
use url::Url;

#[derive(Debug)]
pub struct ConfigError(String);

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for ConfigError {}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OratioConfigV1 {
    pub version: u32,
    pub asr: AsrRootConfig,
    pub models: Vec<AsrModelConfig>,
}

impl OratioConfigV1 {
    pub fn load_from_path(path: &Path) -> Result<Self, ConfigError> {
        let content = fs::read_to_string(path).map_err(|e| {
            ConfigError(format!(
                "failed to read config file '{}': {e}",
                path.display()
            ))
        })?;

        let config: OratioConfigV1 = serde_yaml::from_str(&content).map_err(|e| {
            ConfigError(format!(
                "failed to parse config file '{}' as YAML: {e}",
                path.display()
            ))
        })?;

        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        use std::collections::HashSet;

        if self.version != 1 {
            return Err(ConfigError(format!(
                "unsupported config version: {} (only version 1 is supported)",
                self.version
            )));
        }

        if self.asr.r#use.trim().is_empty() {
            return Err(ConfigError("asr.use must not be empty".to_string()));
        }

        if self.models.is_empty() {
            return Err(ConfigError("models must not be empty".to_string()));
        }

        let mut names = HashSet::new();
        for model in &self.models {
            model.validate()?;
            let name = model.name().to_string();
            if !names.insert(name.clone()) {
                return Err(ConfigError(format!("duplicate model name: {name}")));
            }
        }

        if self
            .models
            .iter()
            .all(|model| model.name() != self.asr.r#use.as_str())
        {
            return Err(ConfigError(format!(
                "asr.use references unknown model: {}",
                self.asr.r#use
            )));
        }

        Ok(())
    }

    pub fn selected_model(&self) -> Result<&AsrModelConfig, ConfigError> {
        self.models
            .iter()
            .find(|model| model.name() == self.asr.r#use.as_str())
            .ok_or_else(|| {
                ConfigError(format!(
                    "asr.use references unknown model: {}",
                    self.asr.r#use
                ))
            })
    }

    pub fn json_schema() -> schemars::Schema {
        SchemaSettings::draft07()
            .into_generator()
            .into_root_schema_for::<OratioConfigV1>()
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AsrRootConfig {
    /// The selected ASR model name (must exist in `models[].name`)
    #[serde(rename = "use")]
    pub r#use: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "provider", rename_all = "lowercase")]
pub enum AsrModelConfig {
    Funasr(FunasrModelConfig),
    Openai(OpenaiModelConfig),
}

impl AsrModelConfig {
    pub fn name(&self) -> &str {
        match self {
            AsrModelConfig::Funasr(model) => model.name.as_str(),
            AsrModelConfig::Openai(model) => model.name.as_str(),
        }
    }

    fn validate(&self) -> Result<(), ConfigError> {
        match self {
            AsrModelConfig::Funasr(model) => model.validate(),
            AsrModelConfig::Openai(model) => model.validate(),
        }
    }
}

fn default_funasr_mode() -> String {
    "offline".to_string()
}

fn default_funasr_chunk_size() -> Vec<u32> {
    vec![5, 10, 5]
}

fn default_funasr_itn() -> bool {
    true
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FunasrModelConfig {
    pub name: String,
    pub ws_url: String,

    #[serde(default = "default_funasr_mode")]
    pub mode: String,

    #[serde(default = "default_funasr_chunk_size")]
    pub chunk_size: Vec<u32>,

    #[serde(default)]
    pub hotwords: String,

    #[serde(default = "default_funasr_itn")]
    pub itn: bool,
}

impl FunasrModelConfig {
    fn validate(&self) -> Result<(), ConfigError> {
        if self.name.trim().is_empty() {
            return Err(ConfigError("models[].name must not be empty".to_string()));
        }

        if self.ws_url.trim().is_empty() {
            return Err(ConfigError("models[].wsUrl must not be empty".to_string()));
        }

        let url = Url::parse(self.ws_url.trim())
            .map_err(|e| ConfigError(format!("models[].wsUrl is not a valid URL: {e}")))?;
        match url.scheme() {
            "ws" | "wss" => {}
            other => {
                return Err(ConfigError(format!(
                    "models[].wsUrl must use ws/wss scheme, got '{other}'"
                )));
            }
        }
        if url.host_str().is_none() {
            return Err(ConfigError(
                "models[].wsUrl must include a host".to_string(),
            ));
        }

        if self.chunk_size.is_empty() {
            return Err(ConfigError(
                "models[].chunkSize must not be empty".to_string(),
            ));
        }

        Ok(())
    }
}

fn default_openai_api_key_env() -> String {
    "OPENAI_API_KEY".to_string()
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenaiModelConfig {
    pub name: String,
    pub model: String,

    pub api_base: Option<String>,

    #[serde(default = "default_openai_api_key_env")]
    pub api_key_env: String,

    pub language: Option<String>,
    pub prompt: Option<String>,
    pub temperature: Option<f32>,
}

impl OpenaiModelConfig {
    fn validate(&self) -> Result<(), ConfigError> {
        if self.name.trim().is_empty() {
            return Err(ConfigError("models[].name must not be empty".to_string()));
        }

        if self.model.trim().is_empty() {
            return Err(ConfigError("models[].model must not be empty".to_string()));
        }

        if let Some(api_base) = self.api_base.as_deref() {
            let api_base = api_base.trim();
            if api_base.is_empty() {
                return Err(ConfigError(
                    "models[].apiBase must not be empty when provided".to_string(),
                ));
            }

            let url = Url::parse(api_base)
                .map_err(|e| ConfigError(format!("models[].apiBase is not a valid URL: {e}")))?;
            match url.scheme() {
                "http" | "https" => {}
                other => {
                    return Err(ConfigError(format!(
                        "models[].apiBase must use http/https scheme, got '{other}'"
                    )));
                }
            }
            if url.host_str().is_none() {
                return Err(ConfigError(
                    "models[].apiBase must include a host".to_string(),
                ));
            }
        }

        if self.api_key_env.trim().is_empty() {
            return Err(ConfigError(
                "models[].apiKeyEnv must not be empty".to_string(),
            ));
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_valid_funasr_config() {
        let yaml = r#"
version: 1
asr:
  use: funasr-local
models:
  - name: funasr-local
    provider: funasr
    wsUrl: ws://127.0.0.1:10095
"#;
        let config: OratioConfigV1 = serde_yaml::from_str(yaml).expect("parse yaml");
        config.validate().expect("validate config");
    }

    #[test]
    fn reject_unsupported_version() {
        let yaml = r#"
version: 2
asr:
  use: funasr-local
models:
  - name: funasr-local
    provider: funasr
    wsUrl: ws://127.0.0.1:10095
"#;
        let config: OratioConfigV1 = serde_yaml::from_str(yaml).expect("parse yaml");
        let err = config.validate().expect_err("expected version error");
        assert!(
            err.to_string().contains("unsupported config version"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn reject_unknown_fields() {
        let yaml = r#"
version: 1
asr:
  use: funasr-local
models:
  - name: funasr-local
    provider: funasr
    wsUrl: ws://127.0.0.1:10095
    unknownField: 123
"#;
        let err = serde_yaml::from_str::<OratioConfigV1>(yaml).expect_err("expected yaml error");
        assert!(
            err.to_string().to_lowercase().contains("unknown field"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn schema_generation_contains_expected_keys() {
        let schema = OratioConfigV1::json_schema();
        let json = serde_json::to_string(&schema).expect("schema to json");
        assert!(json.contains("\"version\""));
        assert!(json.contains("\"asr\""));
        assert!(json.contains("\"use\""));
        assert!(json.contains("\"models\""));
        assert!(json.contains("\"provider\""));
        assert!(json.contains("\"wsUrl\""));
        assert!(json.contains("\"apiBase\""));
        assert!(json.contains("\"definitions\""));
    }
}
