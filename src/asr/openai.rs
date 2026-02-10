use async_trait::async_trait;

use async_openai::Client;
use async_openai::config::OpenAIConfig;
use async_openai::types::audio::{AudioInput, CreateTranscriptionRequestArgs};

use crate::audio::wav_bytes_from_samples;
use crate::config::OpenaiModelConfig;

use super::{AsrProvider, AsrResult};

pub struct OpenaiProvider {
    client: Client<OpenAIConfig>,
    model: String,
    language: Option<String>,
    prompt: Option<String>,
    temperature: Option<f32>,
    friendly: bool,
}

impl OpenaiProvider {
    pub fn new(config: &OpenaiModelConfig, friendly: bool) -> AsrResult<Self> {
        let api_key = std::env::var(config.api_key_env.trim()).map_err(|_| {
            std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!(
                    "missing OpenAI API key environment variable: {}",
                    config.api_key_env
                ),
            )
        })?;

        let mut openai_config = OpenAIConfig::new().with_api_key(api_key);
        if let Some(api_base) = config.api_base.as_deref() {
            openai_config = openai_config.with_api_base(api_base.trim().to_string());
        }

        Ok(Self {
            client: Client::with_config(openai_config),
            model: config.model.clone(),
            language: config.language.clone(),
            prompt: config.prompt.clone(),
            temperature: config.temperature,
            friendly,
        })
    }
}

#[async_trait(?Send)]
impl AsrProvider for OpenaiProvider {
    async fn transcribe(&mut self, samples: &[f32]) -> AsrResult<String> {
        if samples.is_empty() {
            return Err(
                std::io::Error::new(std::io::ErrorKind::InvalidInput, "no audio samples").into(),
            );
        }

        if self.friendly {
            println!("🌐 正在请求 OpenAI Audio transcriptions ...");
        }

        let wav_bytes = wav_bytes_from_samples(samples, 16000)?;
        let file = AudioInput::from_vec_u8("oratio.wav".to_string(), wav_bytes);

        let mut request = CreateTranscriptionRequestArgs::default();
        request.file(file).model(self.model.clone());
        if let Some(language) = self.language.clone() {
            request.language(language);
        }
        if let Some(prompt) = self.prompt.clone() {
            request.prompt(prompt);
        }
        if let Some(temperature) = self.temperature {
            request.temperature(temperature);
        }
        let request = request.build()?;

        let response = self.client.audio().transcription().create(request).await?;

        Ok(response.text)
    }
}
