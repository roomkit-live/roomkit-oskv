//! Composition of the RoomKit providers used by the desktop.
use crate::{
    chatgpt,
    config::{Provider, Result},
};
use roomkit::voice::{
    AudioCaptureSource, CaptureOptions, StreamingSttAdapter, StreamingSttAdapterOptions,
    SttProvider,
};
use roomkit_ai::{AiContext, AiProvider, DynAiProvider, ModelInfo, ProviderError};
use roomkit_auth::Model;
use roomkit_providers_local_audio::LocalMicSource;
#[cfg(not(target_os = "linux"))]
use roomkit_providers_mlx_audio::{MlxAudioSttOptions, MlxAudioSttProvider};
use roomkit_providers_openai::{OpenAi, OpenAiApi, OpenAiConfig, TokenSource, set_strict_tools};
#[cfg(target_os = "linux")]
use roomkit_providers_transcribe_cpp::{TranscribeCppSttOptions, TranscribeCppSttProvider};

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

pub fn planner(saved: &str) -> Result<(Arc<dyn DynAiProvider>, crate::usage::Access)> {
    let model = model_name(saved)?;
    let account = chatgpt::account()?;
    let access = if account.is_some() {
        crate::usage::Access::ChatGpt
    } else {
        crate::usage::Access::Api
    };
    Ok((Arc::new(openai(&model, account.as_ref())?), access))
}

// Only an explicit click requests account metadata. A listing does not prove
// that a model accepts every part of a desktop request.
pub fn list_models() -> Result<Vec<Model>> {
    let account = chatgpt::account()?;
    crate::runtime().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            if let Some(account) = account {
                let mut models = chatgpt::models(chatgpt::active(&account)?).await?;
                models.retain(|model| crate::config::validate_model(&model.id).is_ok());
                return Ok(models);
            }
            let models = openai(DEFAULT_MODEL, None)?
                .list_models()
                .await
                .map_err(error)?;
            Ok(model_ids(models, crate::platform::DESKTOP_CONTROL)
                .into_iter()
                .map(|id| Model {
                    name: id.clone(),
                    id,
                })
                .collect())
        })
        .await
        .map_err(|_| "Model list timed out. Enter the ID manually.")?
    })
}

fn model_ids(models: Vec<ModelInfo>, require_vision: bool) -> Vec<String> {
    let mut ids: Vec<_> = models
        .into_iter()
        .filter(|m| !m.deprecated && (!require_vision || m.supports_vision != Some(false)))
        .map(|m| m.id)
        .filter(|id| crate::config::validate_model(id).is_ok())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn openai(model: &str, account: Option<&roomkit_auth::Account>) -> Result<OpenAi> {
    let source = account
        .map(|a| chatgpt::token_source(chatgpt::active(a)?))
        .transpose()?;
    let config = configuration(model, source, || Provider::OpenAI.load())?;
    let _enter = crate::runtime().enter();
    OpenAi::new(config).map_err(error)
}

fn configuration(
    model: &str,
    source: Option<Arc<dyn TokenSource>>,
    key: impl FnOnce() -> Result<crate::config::Secret>,
) -> Result<OpenAiConfig> {
    let mut config = match source {
        Some(source) => OpenAiConfig {
            base_url: Some(roomkit_auth::CHATGPT_API_ROOT.into()),
            token_source: Some(source),
            tool_namespace: Some(("functions".into(), "Available desktop tools".into())),
            ..OpenAiConfig::new("", model)
        },
        None => OpenAiConfig::new(key()?.as_str(), model),
    };
    config.api = OpenAiApi::Responses;
    config.vision = true;
    config.timeout = Duration::from_secs(35);
    config.max_retries = 0;
    config.extra_body = Some(
        [("parallel_tool_calls".to_owned(), false.into())]
            .into_iter()
            .collect(),
    );
    Ok(config)
}

pub fn constrain(context: &mut AiContext) {
    set_strict_tools(context, true);
}
pub fn error(error: ProviderError) -> &'static str {
    match error.status_code {
        Some(401) => "OpenAI authentication failed. Check Settings.",
        Some(403 | 404) => "This account cannot access the selected model.",
        Some(400) => "Request rejected. Check model compatibility in Settings.",
        Some(429) => "Request limit reached. Check your quota.",
        _ => "Provider unavailable. Check your connection and try again.",
    }
}

pub const SPEECH_ERROR: &str =
    "Local transcription unavailable. Check the speech runtime and model.";

pub async fn speech_for_capture(
    install: crate::speech_setup::Installation,
) -> Result<impl SttProvider> {
    // Other RoomKit applications share the Linux cache. Verify the GGUF before
    // the native loader maps it, off the UI thread.
    #[cfg(target_os = "linux")]
    install
        .prepare(crate::speech_setup::Operation::Check, &|_| {})
        .await?;
    speech(install)
}

pub fn speech(install: crate::speech_setup::Installation) -> Result<impl SttProvider> {
    let language =
        std::env::var("OSKV_STT_LANGUAGE").unwrap_or_else(|_| crate::i18n::language().into());
    #[cfg(target_os = "linux")]
    let local = TranscribeCppSttProvider::new(
        install.weights,
        &TranscribeCppSttOptions {
            language,
            ..Default::default()
        },
    )
    .map_err(|_| SPEECH_ERROR)?;
    #[cfg(not(target_os = "linux"))]
    let local = MlxAudioSttProvider::new(
        install.weights,
        install.python,
        MlxAudioSttOptions {
            language,
            ..Default::default()
        },
    )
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
    assert_eq!(model_ids(vec![text.clone()], false), ["text"]);
    let mut retired = ModelInfo::new("old");
    retired.deprecated = true;
    assert_eq!(
        model_ids(
            vec![
                text,
                retired,
                ModelInfo::new("z"),
                ModelInfo::new("a"),
                ModelInfo::new("z"),
                ModelInfo::new("invalid id")
            ],
            true
        ),
        ["a", "z"]
    );
}

#[cfg(test)]
mod tests;
