pub mod funasr;
pub mod openai;

use async_trait::async_trait;

use crate::config::{AsrModelConfig, OratioConfigV1};

pub type AsrError = Box<dyn std::error::Error>;
pub type AsrResult<T> = Result<T, AsrError>;

#[async_trait(?Send)]
pub trait AsrProvider {
    async fn transcribe(&mut self, samples: &[f32]) -> AsrResult<String>;
}

pub fn build_provider(config: &OratioConfigV1, friendly: bool) -> AsrResult<Box<dyn AsrProvider>> {
    let model = config
        .selected_model()
        .map_err(|e| -> AsrError { Box::new(e) })?;

    match model {
        AsrModelConfig::Funasr(model) => Ok(Box::new(funasr::FunasrProvider::new(model, friendly))),
        AsrModelConfig::Openai(model) => {
            Ok(Box::new(openai::OpenaiProvider::new(model, friendly)?))
        }
    }
}
