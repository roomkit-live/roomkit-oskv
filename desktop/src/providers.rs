//! Composition of the RoomKit providers used by the desktop.
mod catalog;
mod images;

use crate::{
    cause::{Cause, logged, note, report},
    chatgpt,
    config::{Connection, Effort, Preferences, Preset, Provider, Result, Secret},
    usage::Access,
};
pub use images::image_size;
use roomkit::voice::{
    AudioCaptureSource, CaptureOptions, StreamingSttAdapter, StreamingSttAdapterOptions,
    SttProvider,
};
use roomkit_ai::{AiContext, AiProvider, DynAiProvider, FinishReason, ModelInfo, ProviderError};
use roomkit_auth::Model;
use roomkit_providers_anthropic::{
    Anthropic, AnthropicConfig, set_single_tool_call, set_volatile_message,
};
use roomkit_providers_gemini::{Gemini, GeminiConfig};
use roomkit_providers_local_audio::LocalMicSource;
#[cfg(target_os = "macos")]
use roomkit_providers_mlx_audio::{MlxAudioSttOptions, MlxAudioSttProvider};
use roomkit_providers_openai::{OpenAi, OpenAiApi, OpenAiConfig, TokenSource, set_strict_tools};
#[cfg(not(target_os = "macos"))]
use roomkit_providers_transcribe_cpp::{TranscribeCppSttOptions, TranscribeCppSttProvider};

use roomkit_tools_secrets::SecretVault;
use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};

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

#[derive(Clone)]
pub struct Client {
    pub provider: Arc<dyn DynAiProvider>,
    pub access: Access,
    pub tool_finish: FinishReason,
    effort: Effort,
}

impl Client {
    pub fn new(provider: Arc<dyn DynAiProvider>, access: Access) -> Self {
        Self {
            provider,
            access,
            tool_finish: FinishReason::ToolCalls,
            effort: Effort::default(),
        }
    }

    pub fn effort(&self) -> Effort {
        self.effort
    }

    fn with_effort(mut self, effort: Effort) -> Self {
        self.effort = effort;
        self
    }

    pub fn prepare(&self, context: &mut AiContext) {
        context.reasoning_effort = self.effort.request();
        set_strict_tools(context, true);
        // OSKV refuses a reply with two calls. Each provider reads its own option.
        set_single_tool_call(context, true);
        // The last message holds a new image each time. Claude charges more to
        // keep it for a later request, and none would read it.
        set_volatile_message(context, true);
    }
}

// One immutable connection per voice call or typed command. Resolve it on
// the first worker, never on the UI thread. Concurrent previews and the final
// request share even a denied Keychain lookup until the user starts a new call.
#[derive(Default)]
pub struct Session {
    preferences: Preferences,
    client: OnceLock<Result<Client>>,
    #[cfg(test)]
    secrets: Option<Arc<SecretVault>>,
}

impl Session {
    pub fn new(preferences: &Preferences) -> Arc<Self> {
        Arc::new(Self {
            preferences: preferences.clone(),
            client: OnceLock::new(),
            #[cfg(test)]
            secrets: None,
        })
    }

    pub fn preferences(&self) -> &Preferences {
        &self.preferences
    }

    /// The secrets that the model can name, as saved when this task starts. A
    /// test never reads those of the person who runs it.
    pub fn secrets(&self) -> Option<Arc<SecretVault>> {
        #[cfg(test)]
        return self.secrets.clone();
        #[cfg(not(test))]
        crate::secrets::load()
    }

    pub fn planner(&self) -> Result<Client> {
        self.connect_with(connect)
    }

    fn connect_with(&self, open: impl FnOnce(&Preferences) -> Result<Client>) -> Result<Client> {
        self.client.get_or_init(|| open(&self.preferences)).clone()
    }

    /// A session whose planner was built by the test, so no key is read from
    /// the keychain.
    #[cfg(all(test, target_os = "linux"))]
    pub fn with_client(
        preferences: &Preferences,
        client: Client,
        secrets: Option<Arc<SecretVault>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            preferences: preferences.clone(),
            client: OnceLock::from(Ok(client)),
            secrets,
        })
    }
}

/// The OpenAI Responses planner of the app, sending through `transport`.
#[cfg(all(test, target_os = "linux"))]
pub fn transport_client(
    model: &str,
    effort: Effort,
    transport: Arc<dyn roomkit_providers_openai::HttpTransport>,
) -> Result<Client> {
    // The transport answers in place of the provider and needs no key.
    let config = configuration(model, None, || Ok(zeroize::Zeroizing::new("unused".into())))?;
    let _enter = crate::runtime().enter();
    let provider = OpenAi::with_transport(config, transport).map_err(|_| "Planner unavailable.")?;
    Ok(Client::new(Arc::new(provider), Access::Api).with_effort(effort))
}

/// The planner `connect` builds for these preferences, with a key the test
/// holds in memory instead of one from the keychain. Without a connection,
/// it is OpenAI with an API key.
#[cfg(all(test, target_os = "linux"))]
pub fn keyed_client(prefs: &Preferences, key: &Secret) -> Result<Client> {
    crate::config::validate(key)?;
    match prefs.selected()? {
        Some(profile) => {
            profile.validate_model(&profile.model)?;
            Ok(Adapter::new(profile, key)?
                .into_client()
                .with_effort(profile.effort))
        }
        None => {
            let model = model_name(&prefs.model)?;
            let provider = client(configuration(&model, None, || Ok(key.clone()))?)?;
            Ok(Client::new(Arc::new(provider), Access::Api).with_effort(prefs.effort))
        }
    }
}

fn connect(prefs: &Preferences) -> Result<Client> {
    match prefs.selected()? {
        Some(profile) => {
            profile.validate_model(&profile.model)?;
            let adapter = Adapter::new(profile, &profile.load()?)?;
            Ok(adapter.into_client().with_effort(profile.effort))
        }
        None => {
            let model = model_name(&prefs.model)?;
            let account = chatgpt::account()?;
            let access = if account.is_some() {
                Access::ChatGpt
            } else {
                Access::Api
            };
            Ok(
                Client::new(Arc::new(openai(&model, account.as_ref())?), access)
                    .with_effort(prefs.effort),
            )
        }
    }
}

/// The most tokens of a reply, with the reasoning before it. The adapters allow
/// 1024, which cuts a drawing of a few strokes. It is a ceiling: a request costs
/// what the model writes, and the planner stops it after a time.
const REPLY_TOKENS: u32 = 16_000;

// RoomKit exposes discovery on AiProvider and streaming on DynAiProvider.
// Use the same constructor for both so an account is always queried at its own endpoint.
enum Adapter {
    Anthropic(Anthropic),
    Gemini(Gemini),
    Chat(OpenAi),
}
impl Adapter {
    fn new(profile: &Connection, token: &str) -> Result<Self> {
        let _enter = crate::runtime().enter();
        profile.endpoint()?;
        let timeout = Duration::from_secs(35);
        match profile.preset {
            Some(Preset::Anthropic) => Anthropic::new(AnthropicConfig {
                timeout,
                max_tokens: REPLY_TOKENS,
                max_retries: 0,
                ..AnthropicConfig::new(token, &profile.model)
            })
            .map(Self::Anthropic)
            .map_err(error),
            Some(Preset::Google) => Gemini::new(GeminiConfig {
                timeout,
                max_tokens: REPLY_TOKENS,
                model: profile.model.clone(),
                ..GeminiConfig::new(token)
            })
            .map(Self::Gemini)
            .map_err(error),
            Some(Preset::OpenRouter) | None => OpenAi::new(compatible_config(profile, token)?)
                .map(Self::Chat)
                .map_err(error),
        }
    }

    fn into_client(self) -> Client {
        match self {
            Self::Anthropic(p) => Client::new(Arc::new(p), Access::Api),
            // The Gemini API ends both text and complete function calls with STOP.
            Self::Gemini(p) => Client {
                tool_finish: FinishReason::Stop,
                ..Client::new(Arc::new(p), Access::Api)
            },
            Self::Chat(p) => Client::new(Arc::new(p), Access::Api),
        }
    }

    async fn list_models(&self) -> std::result::Result<Vec<ModelInfo>, ProviderError> {
        match self {
            Self::Anthropic(p) => p.list_models().await,
            Self::Gemini(p) => p.list_models().await,
            Self::Chat(p) => p.list_models().await,
        }
    }
}

fn compatible_config(profile: &Connection, token: &str) -> Result<OpenAiConfig> {
    let mut config = OpenAiConfig {
        base_url: Some(profile.endpoint()?),
        ..OpenAiConfig::new(token, &profile.model)
    };
    // Another server can have a small context, and refuse a request that
    // reserves too much of it. It keeps the limit of the adapter.
    if profile.preset == Some(Preset::OpenRouter) {
        config.max_tokens = Some(REPLY_TOKENS);
    }
    Ok(desktop_config(config, OpenAiApi::ChatCompletions))
}

fn client(config: OpenAiConfig) -> Result<OpenAi> {
    let _enter = crate::runtime().enter();
    OpenAi::new(config).map_err(error)
}

// The editor can query a public catalogue before saving a token. Resolve a
// saved credential on the worker only for its original connection.
pub fn list_connection_models(profile: &Connection, token: Option<Secret>) -> Result<Vec<Model>> {
    let token = match token {
        Some(value) => value,
        None => profile.load()?,
    };
    if token.is_empty() && matches!(profile.preset, Some(Preset::Google | Preset::Anthropic)) {
        return Err("Add a token for the selected provider.");
    }
    let client = Adapter::new(profile, &token)?;
    crate::runtime().block_on(async {
        let models = tokio::time::timeout(Duration::from_secs(15), client.list_models())
            .await
            .map_err(logged("model list", LIST_TIMEOUT))?
            .map_err(error)?;
        Ok(catalog::planning_models(
            Some(profile),
            models,
            crate::platform::DESKTOP_CONTROL,
        ))
    })
}

// Only an explicit click requests account metadata. A listing does not prove
// that a model accepts every part of a desktop request.
pub fn list_models() -> Result<Vec<Model>> {
    let account = chatgpt::account()?;
    crate::runtime().block_on(async {
        tokio::time::timeout(Duration::from_secs(15), async {
            if let Some(account) = account {
                let mut models = chatgpt::models(chatgpt::active(&account)?).await?;
                models.retain(|model| {
                    crate::config::validate_model(&model.id).is_ok()
                        && !catalog::specialized(&model.id, &model.name)
                });
                return Ok(models);
            }
            let models = openai(DEFAULT_MODEL, None)?
                .list_models()
                .await
                .map_err(error)?;
            Ok(catalog::planning_models(
                None,
                models,
                crate::platform::DESKTOP_CONTROL,
            ))
        })
        .await
        .map_err(logged("model list", LIST_TIMEOUT))?
    })
}

fn openai(model: &str, account: Option<&roomkit_auth::Account>) -> Result<OpenAi> {
    let source = account
        .map(|a| chatgpt::token_source(chatgpt::active(a)?))
        .transpose()?;
    client(configuration(model, source, || Provider::OpenAI.load())?)
}

fn configuration(
    model: &str,
    source: Option<Arc<dyn TokenSource>>,
    key: impl FnOnce() -> Result<crate::config::Secret>,
) -> Result<OpenAiConfig> {
    let config = match source {
        Some(source) => OpenAiConfig {
            base_url: Some(roomkit_auth::CHATGPT_API_ROOT.into()),
            token_source: Some(source),
            tool_namespace: Some(("functions".into(), "Available desktop tools".into())),
            ..OpenAiConfig::new("", model)
        },
        None => OpenAiConfig::new(key()?.as_str(), model),
    };
    Ok(desktop_config(config, OpenAiApi::Responses))
}

fn desktop_config(mut config: OpenAiConfig, api: OpenAiApi) -> OpenAiConfig {
    config.api = api;
    config.vision = true;
    config.timeout = Duration::from_secs(35);
    config.max_retries = 0;
    config.extra_body = Some(
        [("parallel_tool_calls".to_owned(), false.into())]
            .into_iter()
            .collect(),
    );
    config
}

pub fn error(error: ProviderError) -> &'static str {
    note("model provider", error.cause());
    match error.status_code {
        Some(401) => "Provider authentication failed. Check Settings.",
        Some(403 | 404) => "This account cannot access the selected model.",
        // OpenRouter counts the longest possible reply before it starts.
        Some(402) => "Not enough credit with the provider. Check your account.",
        Some(400) => "Request rejected. Check model compatibility in Settings.",
        Some(429) => "Request limit reached. Check your quota.",
        _ => "Provider unavailable. Check your connection and try again.",
    }
}

const LIST_TIMEOUT: &str = "Model list timed out. Enter the ID manually.";

pub const SPEECH_ERROR: &str =
    "Local transcription unavailable. Check the speech runtime and model.";

pub async fn speech_for_capture(
    install: crate::speech_setup::Installation,
) -> Result<impl SttProvider> {
    // Other RoomKit applications share the Linux cache. Verify the GGUF before
    // the native loader maps it, off the UI thread.
    #[cfg(not(target_os = "macos"))]
    install
        .prepare(crate::speech_setup::Operation::Check, &|_| {})
        .await?;
    speech(&install)
}

pub fn speech(install: &crate::speech_setup::Installation) -> Result<impl SttProvider + use<>> {
    let language =
        std::env::var("OSKV_STT_LANGUAGE").unwrap_or_else(|_| crate::i18n::language().into());
    #[cfg(not(target_os = "macos"))]
    let local = TranscribeCppSttProvider::new(
        install.weights.clone(),
        &TranscribeCppSttOptions {
            language,
            ..Default::default()
        },
    )
    .map_err(|error| report("speech · configuration", error, SPEECH_ERROR))?;
    #[cfg(target_os = "macos")]
    let local = MlxAudioSttProvider::new(
        install.weights.clone(),
        install.python.clone(),
        MlxAudioSttOptions {
            language,
            ..Default::default()
        },
    )
    .map_err(|error| report("speech · configuration", error, SPEECH_ERROR))?;

    StreamingSttAdapter::new(Arc::new(local), StreamingSttAdapterOptions::default())
        .map_err(|error| report("speech · configuration", error, SPEECH_ERROR))
}

pub const MIC_ERROR: &str = "Microphone unavailable. Check audio input and permissions.";

pub fn microphone() -> Result<Arc<dyn AudioCaptureSource>> {
    let config = CaptureOptions {
        sample_rate: 16_000,
        backlog_seconds: 0.02,
        ..Default::default()
    };
    let mic = LocalMicSource::new(config, None)
        .map_err(|error| report("microphone · configuration", error, MIC_ERROR))?;
    Ok(Arc::new(mic))
}

#[cfg(test)]
mod tests;
