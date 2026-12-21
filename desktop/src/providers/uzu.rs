//! One RoomKit runtime for typed requests, voice previews and interruptions.
use super::*;
use roomkit_providers_uzu::{Uzu, UzuConfig};
use std::sync::OnceLock;

pub const MODEL: &str = "trymirai/Qwen4-35B-A3B-M";
const PLATFORM: &str = "Uzu requires an Apple silicon Mac with macOS 27 or later.";
const UNAVAILABLE: &str = "Qwen4 unavailable. Check the local model and available memory.";

pub(super) static BACKEND: Backend = Backend {
    label: "Uzu · Qwen4",
    model: MODEL,
    privacy: "Uzu processes text and screen images on this Mac. No API key required.",
    setup: Setup::Local {
        action: "Install or check · 32 GB",
        requirements: "Qwen4 runs locally on Apple silicon with macOS 27 or later. Install once (about 32 GB). Existing Mirai weights are reused.",
        install,
    },
    connect: |_| client().map(|p| p as _),
    configure: |_| {},
    error: |_| UNAVAILABLE,
};

fn client() -> Result<Arc<Uzu>> {
    static LOCAL: OnceLock<Result<Arc<Uzu>>> = OnceLock::new();
    LOCAL
        .get_or_init(|| {
            Uzu::new(UzuConfig {
                model: MODEL.into(),
                download_missing: false,
                persist_kv_cache: false,
                ..Default::default()
            })
            .map(Arc::new)
            .map_err(|_| PLATFORM)
        })
        .clone()
}

// Only an explicit installation request can fetch weights. The provider owns
// the Mirai catalogue, revision checks and storage.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn install() -> Result<()> {
    let provider = client()?;
    crate::runtime().block_on(async {
        let models = provider.managed_models().await.map_err(BACKEND.error)?;
        let model = models.iter().find(|m| m.id == MODEL).ok_or(UNAVAILABLE)?;
        provider
            .install_model(MODEL, &model.revision, &Default::default(), |_, _| {})
            .await
            .map_err(BACKEND.error)?;
        provider.prepare_model().await.map_err(BACKEND.error)?;
        Ok(())
    })
}

#[cfg(not(all(target_os = "macos", target_arch = "aarch64")))]
fn install() -> Result<()> {
    Err(PLATFORM)
}

#[test]
#[ignore = "requires macOS 27 and the installed Qwen4 Mirai checkpoint"]
fn qwen4_plans_a_click_from_a_synthetic_screen() {
    use crate::action::Action;
    use crate::planner::{Command, Decision, Planner};
    use image::RgbImage;

    assert!(model_override().is_none(), "Unset OSKV_MODEL for this test");
    // Refuse to install a missing checkpoint when running the smoke test.
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        let models = crate::runtime()
            .block_on(client().unwrap().managed_models())
            .unwrap();
        assert!(models.iter().any(|m| m.id == MODEL && m.installed));
        install().unwrap();
    }
    let provider = planner(MODEL).unwrap();
    assert_eq!(provider.dyn_name(), "uzu");
    let second = planner(MODEL).unwrap();
    assert!(Arc::ptr_eq(&provider, &second));
    assert!(provider.dyn_supports_vision() && provider.dyn_supports_structured_streaming());
    let screen = RgbImage::from_fn(960, 640, |x, y| {
        image::Rgb(match (x, y) {
            (580..780, 100..260) => [255, 0, 0],
            (140..340, 380..540) => [0, 0, 255],
            _ => [255, 255, 255],
        })
    });
    for (provider, color, x, y) in [
        (provider, "red", 580..780, 100..260),
        (second, "blue", 140..340, 380..540),
    ] {
        let planner = Planner::new(
            provider,
            Command::Text(format!("Click the center of the {color} square.")),
        );
        let Decision::Act(_, actions) = planner.decide(&screen, |_| Ok(())).unwrap() else {
            panic!("Expected a click proposal");
        };
        assert!(
            matches!(actions.as_slice(), [Action::Click { x: px, y: py }] if x.contains(px) && y.contains(py)),
            "{actions:?}"
        );
    }
}
