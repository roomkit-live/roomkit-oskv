//! Discovery is a convenience. A manually entered ID still goes through the
//! usual validation, even if the server's catalogue is incomplete.
use super::{Connection, Model, ModelInfo};
use roomkit_ai::{SPEECH_CAPABILITY, TRANSCRIPTION_CAPABILITY, image::ImageProvider};
use roomkit_providers_gemini::GeminiImage;
use roomkit_providers_openai::{OpenAiImage, OpenRouterImage};
use std::{collections::HashSet, sync::LazyLock};

static IMAGE_MODELS: LazyLock<HashSet<String>> = LazyLock::new(|| {
    [
        GeminiImage::available_models(),
        OpenAiImage::available_models(),
        OpenRouterImage::available_models(),
    ]
    .into_iter()
    .flatten()
    .map(|entry| entry.id().to_ascii_lowercase())
    .collect()
});

// Some catalogues list input modalities only. An image generator can accept
// screenshots too. Match family names at word boundaries, including routed IDs.
pub(super) fn specialized(id: &str, name: &str) -> bool {
    let id = id.to_ascii_lowercase();
    let base = id.split(':').next().unwrap_or_default();
    let family = base.rsplit('/').next().unwrap_or_default();
    IMAGE_MODELS.contains(base)
        || IMAGE_MODELS.contains(family)
        || family.contains("nano-banana")
        || name.to_ascii_lowercase().contains("nano banana")
        || family.starts_with("gpt-image-")
        || family.ends_with("-image-preview")
        || family.split(['-', '_', '.']).any(|word| {
            matches!(
                word,
                "live"
                    | "realtime"
                    | "audio"
                    | "tts"
                    | "transcribe"
                    | "whisper"
                    | "embedding"
                    | "embeddings"
                    | "moderation"
                    | "rerank"
                    | "imagen"
                    | "veo"
                    | "sora"
            )
        })
}

pub(super) fn planning_models(
    profile: Option<&Connection>,
    models: Vec<ModelInfo>,
    require_vision: bool,
) -> Vec<Model> {
    let mut choices: Vec<_> = models
        .into_iter()
        .filter(|m| {
            !m.deprecated
                && !(require_vision && m.supports_vision == Some(false))
                && !m.capabilities.iter().any(|c| {
                    matches!(
                        c.as_str(),
                        SPEECH_CAPABILITY | TRANSCRIPTION_CAPABILITY | "full_duplex"
                    )
                })
                && profile
                    .map_or_else(
                        || crate::config::validate_model(&m.id),
                        |profile| profile.validate_model(&m.id),
                    )
                    .is_ok()
        })
        .map(|m| Model {
            name: m
                .display_name
                .filter(|s| {
                    !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control)
                })
                .unwrap_or_else(|| m.id.clone()),
            id: m.id,
        })
        .filter(|m| !specialized(&m.id, &m.name))
        .collect();
    choices.sort_by(|a, b| a.id.cmp(&b.id));
    choices.dedup_by(|a, b| a.id == b.id);
    choices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_keeps_unknown_models_and_respects_the_platform() {
        let mut text = ModelInfo::new("text");
        text.supports_vision = Some(false);
        let mut retired = ModelInfo::new("old");
        retired.deprecated = true;
        let mut speech = ModelInfo::new("special");
        speech.capabilities.push(SPEECH_CAPABILITY.into());
        let mut cards = vec![text, retired, speech];
        cards.extend(["z", "a", "z", "invalid id"].map(ModelInfo::new));
        let ids = |vision| {
            planning_models(None, cards.clone(), vision)
                .into_iter()
                .map(|m| m.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(true), ["a", "z"]);
        assert_eq!(ids(false), ["a", "text", "z"]);
    }

    #[test]
    fn discovery_omits_media_models_even_when_they_accept_images() {
        for id in [
            "gemini-nano-banana-2.1",
            "google/gemini-nano-banana-3:free",
            "gemini-live-1",
            "gemini-live-duplex-1",
            "gpt-image-1",
            "gemini-2.5-flash-preview-tts",
            "black-forest-labs/flux.2-pro",
        ] {
            assert!(specialized(id, id), "{id}");
        }
        assert!(specialized("unlisted-alias", "Nano Banana 3"));
        for id in [
            "gpt-5-nano",
            "gemini-2.5-flash",
            "live/olive-vision",
            "my-image-understanding",
        ] {
            assert!(!specialized(id, id), "{id}");
        }
    }
}
