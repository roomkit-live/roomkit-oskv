// A process-wide monotonic clock makes overlapping voice, video and model
// activity comparable.
mod timings {
    use std::sync::LazyLock;
    use std::time::Instant;
    pub static ENABLED: LazyLock<bool> =
        LazyLock::new(|| std::env::var_os("OSKV_TIMINGS").is_some());
    pub static TRANSCRIPTS: LazyLock<bool> =
        LazyLock::new(|| std::env::var("OSKV_LOG_TRANSCRIPTS").as_deref() == Ok("1"));
    pub static REPLIES: LazyLock<bool> =
        LazyLock::new(|| std::env::var("OSKV_LOG_REPLIES").as_deref() == Ok("1"));
    pub static START: LazyLock<Instant> = LazyLock::new(Instant::now);
}
macro_rules! timing {
    ($($args:tt)*) => {
        if *crate::timings::ENABLED {
            use std::io::Write as _;
            let at = crate::timings::START.elapsed().as_millis();
            // A reader that is gone must not stop the app, as with `eprintln!`.
            let _ = writeln!(std::io::stderr(), "{} · t_ms={at}", format_args!($($args)*));
        }
    };
}

mod action;
mod caption;
mod cause;
mod chatgpt;
mod config;
mod confirmation;
mod delivery;
mod dialogue;
mod dictation;
mod drawing;
mod frames;
mod i18n;
mod intent;
mod mcp;
mod planner;
mod platform;
mod providers;
mod secrets;
mod session;
mod speech_setup;
mod telemetry;
mod ui;
mod usage;
mod voice;
mod whatsapp;

use eframe::egui;
use std::process::ExitCode;

fn runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: std::sync::LazyLock<tokio::runtime::Runtime> =
        std::sync::LazyLock::new(|| tokio::runtime::Runtime::new().expect("RoomKit runtime"));
    &RUNTIME
}

fn configured_model() -> String {
    let Ok(preferences) = config::Profile::saved_preferences() else {
        return "preferences unreadable".into();
    };
    match preferences.selected() {
        Ok(Some(profile)) => profile.model.clone(),
        _ => providers::model_name(&preferences.model)
            .unwrap_or_else(|_| "invalid OSKV_MODEL".into()),
    }
}

fn demo_mode(command: Option<&str>) -> bool {
    command == Some("demo") || !platform::DESKTOP_CONTROL
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[test]
fn linux_and_windows_use_the_real_profile_unless_demo_is_explicit() {
    assert!(!demo_mode(None));
    assert!(!demo_mode(Some("settings")));
    assert!(demo_mode(Some("demo")));
}

/// Close the terminal window that Windows opens for OSKV alone, when it starts
/// from Explorer. OSKV acts on the window in front, which could be that one. A
/// terminal that the user opened has its shell in it too, and stays.
#[cfg(target_os = "windows")]
fn leave_console() {
    use std::io::{IsTerminal as _, stderr, stdin, stdout};
    use windows::Win32::System::Console::{
        FreeConsole, GetConsoleProcessList, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
        SetStdHandle,
    };
    // An agent's pipes stay. Rust discards what goes to a missing stream.
    let streams = [
        (STD_INPUT_HANDLE, stdin().is_terminal()),
        (STD_OUTPUT_HANDLE, stdout().is_terminal()),
        (STD_ERROR_HANDLE, stderr().is_terminal()),
    ];
    let mut processes = [0; 2];
    // SAFETY: the buffer outlives the call. The streams of the closed console
    // are cleared, so nothing writes to a handle that Windows gives out again.
    unsafe {
        if GetConsoleProcessList(&mut processes) != 1 || FreeConsole().is_err() {
            return;
        }
        for (stream, terminal) in streams {
            if terminal {
                let _ = SetStdHandle(stream, Default::default());
            }
        }
    }
}

fn main() -> ExitCode {
    std::sync::LazyLock::force(&timings::START);
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let [command, args @ ..] = args.as_slice()
        && command == "secrets"
    {
        return secrets::command(args);
    }
    // Only the person who sets up the agent can let it see the screen.
    let screenshots = args == ["mcp", "--screenshots"];
    if args.len() > 1 && !screenshots {
        eprintln!("{}", i18n::tr("Expected one command. Use --help."));
        return ExitCode::FAILURE;
    }
    let page = match args.first().map(String::as_str) {
        None => ui::Page::Bar,
        Some("settings") => ui::Page::Settings,
        Some("about") => ui::Page::About,
        Some("demo" | "mcp" | mcp::WINDOW) => ui::Page::Bar,
        Some("setup-voice" | "check-voice") => {
            let op = if args[0] == "setup-voice" {
                speech_setup::Operation::Install
            } else {
                speech_setup::Operation::Check
            };
            return match runtime().block_on(speech_setup::check(op, |progress| {
                let label = i18n::tr(progress.label());
                match progress.percent() {
                    Some(n) if n % 10 == 0 => eprintln!("{label} {n}%"),
                    Some(_) => {}
                    None => eprintln!("{label}"),
                }
            })) {
                Ok(()) => {
                    println!("{}", i18n::tr("Local transcription ready."));
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("{}", i18n::tr(error.into()));
                    ExitCode::FAILURE
                }
            };
        }
        Some("--version") => {
            println!(
                "OSKV {} · {}",
                env!("CARGO_PKG_VERSION"),
                configured_model()
            );
            return ExitCode::SUCCESS;
        }
        arg => {
            println!(
                "OSKV · Voice assistant\n\n  oskv             Open the bar\n  oskv settings    Providers, models, keys, permissions and personalization\n  oskv setup-voice Install and verify optional local speech\n  oskv check-voice Test local speech offline without the microphone\n  oskv secrets     Passwords that a model can use without reading them\n  oskv about       About and feedback\n  oskv mcp         For an agent to start. Add --screenshots to let it see the\n                   window in front\n  oskv demo        Try the bar without network, microphone or real input"
            );
            return if matches!(arg, Some("--help" | "-h")) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }
    };
    let command = args.first().map(String::as_str);
    let demo = demo_mode(command);
    if command == Some("mcp") {
        if demo {
            eprintln!("Desktop control is unavailable on this system.");
            return ExitCode::FAILURE;
        }
        #[cfg(target_os = "windows")]
        leave_console();
        // Agents start their servers long before they need them, if at all, so
        // this process never has a window.
        return match mcp::serve(screenshots) {
            Ok(()) => ExitCode::SUCCESS,
            Err(reason) => {
                eprintln!("{reason}");
                ExitCode::FAILURE
            }
        };
    }
    let opener = (command == Some(mcp::WINDOW)).then(mcp::Opener::watch);
    let profile = if demo {
        None
    } else {
        match config::Profile::open() {
            Ok(p) => Some(p),
            Err(e) => {
                eprintln!("{}", crate::i18n::tr(e));
                return ExitCode::FAILURE;
            }
        }
    };
    timing!("OSKV desktop · started · demo={demo}");
    if !demo {
        timing!("OSKV input · driver={}", platform::driver());
    }
    timing!(
        "OSKV speech · local transcription · {} · selected provider · desktop control={}",
        configured_model(),
        !demo && platform::DESKTOP_CONTROL
    );
    if *timings::TRANSCRIPTS {
        timing!("OSKV voice · logging partial and final transcripts");
    }
    if *timings::REPLIES {
        timing!("OSKV voice · logging final replies");
    }
    #[cfg(target_os = "windows")]
    leave_console();
    let front = platform::front();
    let viewport = egui::ViewportBuilder::default()
        .with_title("OSKV")
        .with_decorations(false)
        .with_transparent(true)
        .with_has_shadow(false)
        .with_resizable(false)
        .with_inner_size(ui::size(page));
    // The Mac takes the icon of the bundle, and Linux also the one of the
    // desktop entry with this name.
    #[cfg(not(target_os = "macos"))]
    let viewport = viewport.with_app_id("live.roomkit.oskv").with_icon(
        eframe::icon_data::from_png_bytes(include_bytes!("../assets/oskv.png"))
            .expect("bundled icon"),
    );
    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        #[cfg(target_os = "linux")]
        event_loop_builder: Some(Box::new(platform::configure_window_backend)),
        #[cfg(target_os = "macos")]
        event_loop_builder: opener
            .is_some()
            .then(|| Box::new(platform::open_in_background) as _),
        ..Default::default()
    };
    if let Err(error) = eframe::run_native(
        "OSKV",
        options,
        Box::new(move |cc| Ok(Box::new(ui::App::new(cc, profile, page, front, opener)))),
    ) {
        eprintln!("Cannot open OSKV. {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
