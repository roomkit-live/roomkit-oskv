//! Composition of the RoomKit providers used by the desktop.
use crate::config::{Provider, Result};
use roomkit::voice::{
    AudioCaptureSource, CaptureOptions, StreamingSttAdapter, StreamingSttAdapterOptions,
    SttProvider,
};
use roomkit_ai::{AiContext, AiProvider, DynAiProvider, ModelInfo, ProviderError};
use roomkit_providers_local_audio::LocalMicSource;
use roomkit_providers_mlx_audio::{MlxAudioSttOptions, MlxAudioSttProvider};
use roomkit_providers_openai::{OpenAi, OpenAiApi, OpenAiConfig, set_strict_tools};

use std::{sync::Arc, time::Duration};

pub const DEFAULT_MODEL: &str = "gpt-6.1-terra";

pub fn model_override() -> Option<String> {
    std::env::var("OSKV_MODEL")
        .ok()
        .map(|id| id.trim().to_owned())
        .filter(|id| !id.is_empty())
}

pub fn model_name(saved: &str) -> Result<String> {
    let id = model_override().unwrap_or_else(|| saved.to_owned());
    crate::config::validate_model(&id)?;
    Ok(id)
}

pub fn planner(saved: &str) -> Result<Arc<dyn DynAiProvider>> {
    openai(&model_name(saved)?).map(|client| Arc::new(client) as _)
}

// Only an explicit click requests account metadata. A listing does not prove
// that a model accepts every part of a desktop request.
pub fn list_models() -> Result<Vec<String>> {
    let client = openai(DEFAULT_MODEL)?;
    let models = crate::runtime().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), client.list_models())
            .await
            .map_err(|_| "Model list timed out. Enter the ID manually.")?
            .map_err(error)
    })?;
    Ok(model_ids(models))
}

fn model_ids(models: Vec<ModelInfo>) -> Vec<String> {
    let mut ids: Vec<_> = models
        .into_iter()
        .filter(|m| !m.deprecated && m.supports_vision != Some(false))
        .map(|m| m.id)
        .filter(|id| crate::config::validate_model(id).is_ok())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn openai(model: &str) -> Result<OpenAi> {
    let key = Provider::OpenAI.load()?;
    let mut config = OpenAiConfig::new(key.as_str(), model);
    config.api = OpenAiApi::Responses;
    config.vision = true;
    config.timeout = Duration::from_secs(35);
    config.max_retries = 0;
    config.extra_body = Some(
        [("parallel_tool_calls".to_owned(), false.into())]
            .into_iter()
            .collect(),
    );
    let _enter = crate::runtime().enter();
    OpenAi::new(config).map_err(error)
}

pub fn constrain(context: &mut AiContext) {
    set_strict_tools(context, true);
}
pub fn error(error: ProviderError) -> &'static str {
    match error.status_code {
        Some(401) => "API key rejected. Check Settings.",
        Some(403 | 404) => "This key cannot access the selected model.",
        Some(400) => "Request rejected. Check model compatibility in Settings.",
        Some(429) => "Request limit reached. Check your quota.",
        _ => "Provider unavailable. Check your connection and try again.",
    }
}

pub const SPEECH_ERROR: &str =
    "Local transcription unavailable. Check the speech runtime and model.";

pub fn speech() -> Result<impl SttProvider> {
    let install = crate::speech_setup::Installation::discover()?;
    install.require_files()?;
    let options = MlxAudioSttOptions {
        language: std::env::var("OSKV_STT_LANGUAGE")
            .unwrap_or_else(|_| crate::i18n::language().into()),
        ..Default::default()
    };
    let local = MlxAudioSttProvider::new(install.weights, install.python, options)
        .map_err(|_| SPEECH_ERROR)?;

    StreamingSttAdapter::new(Arc::new(local), StreamingSttAdapterOptions::default())
        .map_err(|_| SPEECH_ERROR)
}

pub const MIC_ERROR: &str = "Microphone unavailable. Check audio input and permissions.";

pub fn microphone() -> Result<Arc<dyn AudioCaptureSource>> {
    let config = CaptureOptions {
        sample_rate: 16_000,
        backlog_seconds: 0.02,
        ..Default::default()
    };
    let mic = LocalMicSource::new(config, None).map_err(|_| MIC_ERROR)?;
    Ok(Arc::new(mic))
}

#[test]
fn model_listing_keeps_unknown_capabilities_without_guessing_by_name() {
    let mut text = ModelInfo::new("text");
    text.supports_vision = Some(false);
    let mut retired = ModelInfo::new("old");
    retired.deprecated = true;
    assert_eq!(
        model_ids(vec![
            text,
            retired,
            ModelInfo::new("z"),
            ModelInfo::new("a"),
            ModelInfo::new("z"),
            ModelInfo::new("invalid id")
        ]),
        ["a", "z"]
    );
}
