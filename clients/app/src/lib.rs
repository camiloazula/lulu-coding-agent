//! The lulu desktop app (`docs/design/app.md`): a native window drawn by GPUI
//! through gpui-kit, built on the SDK the way `clients/acp` is, never on
//! `clients/cli`.
//!
//! A library so the headless screenshot test drives the same views the
//! binary shows; `main.rs` only calls [`run`].

// The theme JSON handed to gpui-kit is one `json!` literal, deeper than the
// default limit.
#![recursion_limit = "256"]

pub mod assets;
pub mod authorization;
pub mod boot;
pub mod bridge;
pub mod catalog;
pub mod clock;
pub mod composer_draft;
pub mod conversation;
pub mod directory;
pub mod facts;
pub mod fleet;
pub mod glint;
pub mod help_sections;
pub mod history;
pub mod icons;
pub mod keymap;
pub mod menus;
pub mod nav_sections;
pub mod neuron_field;
pub mod notify;
pub mod palette_entries;
pub mod pictures;
pub mod platform;
pub mod popover_rows;
pub mod project_dialog;
pub mod request_parts;
pub mod review;
pub mod scene;
pub mod sessions;
pub mod settings;
pub mod slash;
pub mod tray_popovers;
// The one rule of what a test file is, read by the theme's and icons' scans.
// Built for the library's tests alone and included by path: no dependency on
// `clients/cli`, which the app never takes.
#[cfg(test)]
#[path = "../../cli/src/source_scan.rs"]
mod source_scan;
pub mod starters;
pub mod theme;
pub mod views;
pub mod window_state;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::{Root, TitleBar};
use gpui_kit::{px, size, AppContext as _, Bounds, WindowBounds, WindowOptions};

use crate::bridge::Bridge;
use crate::theme::AppearanceLook;
use crate::views::{Env, Link, SessionView, Shell};
use crate::window_state::WindowState;

/// The product's name, in the menu bar.
pub const APP_NAME: &str = "Lulu";

/// The window's first size, and the least it may be (`app.md` §7: 680 px
/// wide at least, the transcript's least and the pane's beside it, the
/// sidebar floating over them).
pub const WINDOW_SIZE: (f32, f32) = (1280., 820.);
const MIN_SIZE: (f32, f32) = (680., 640.);

/// How long starting the agent may take: the OS keyring may ask the person
/// to unlock it first.
const BOOT_LIMIT: Duration = Duration::from_mins(5);

/// How long quitting waits for the agents' teardown, which bounds itself at
/// five seconds each (`Fleet::shutdown`).
const QUIT_LIMIT: Duration = Duration::from_secs(30);

/// The window's options: the title bar is transparent, so the sidebar runs
/// to the top edge and holds the window controls (§7). `kept` is the size the
/// window was left at, if there is one.
pub fn window_options(cx: &gpui_kit::App, kept: &WindowState) -> WindowOptions {
    let (width, height) = kept.size.map_or(WINDOW_SIZE, |(width, height)| {
        (width.max(MIN_SIZE.0), height.max(MIN_SIZE.1))
    });
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(width), px(height)),
            cx,
        ))),
        window_min_size: Some(size(px(MIN_SIZE.0), px(MIN_SIZE.1))),
        ..TitleBar::window_options()
    }
}

/// Log every panic, caught or not, before the default hook prints it: a
/// window started from Finder has no stderr, so the log file is the only
/// place a panic's message survives.
fn log_panics() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = bridge::panic_message(info.payload());
        let at = info
            .location()
            .map(|at| format!("{}:{}", at.file(), at.line()))
            .unwrap_or_default();
        tracing::error!(panic = %message, at = %at, "panicked");
        default(info);
    }));
}

/// The folder the first session works in: the one the app was started in,
/// unless that is the file system's root (what the Finder starts an app in),
/// in which case the last workspace it was left on, else the home folder.
fn launch_folder(kept: &WindowState) -> std::path::PathBuf {
    let here = std::env::current_dir().ok();
    if let Some(here) = here.filter(|here| here.parent().is_some()) {
        return here;
    }
    kept.workspaces
        .iter()
        .find(|path| path.is_dir())
        .cloned()
        .or_else(|| std::env::var_os("HOME").map(std::path::PathBuf::from))
        .unwrap_or_else(|| std::path::PathBuf::from("/"))
}

/// Start the agent, then open the window over it. On macOS the app ends
/// inside [`gpui_kit::Application::run`] (the system's `terminate:` exits the
/// process), so everything that must happen on the way out happens in the
/// app's quit observer: whatever starts the quit (⌘Q, closing the window,
/// Dock › Quit, logging out), the agents are torn down first, within their
/// limit, and then the log is flushed.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn run() -> anyhow::Result<()> {
    log_panics();
    boot::apply_home()?;
    let bridge = Bridge::new()?;
    let state_path = agent::StorageDirs::lulu_home()
        .root()
        .join(window_state::FILE);
    let kept = WindowState::load(&state_path);
    let folder = launch_folder(&kept);
    let booted = match bridge.block_on_for(BOOT_LIMIT, boot::boot(folder)) {
        Ok(booted) => booted?,
        Err(failed) => anyhow::bail!("the agent did not start: {failed}"),
    };
    let boot::Booted {
        op_tx,
        events,
        fleet,
        memory,
        workspace,
        folders,
        facts,
        saver,
        integrations,
        catalog,
        notices,
        telemetry,
    } = booted;
    let notifying = saver.config().app.notifications();
    let events = bridge.forward(events, |event| event);
    let env = Env {
        fleet: fleet.clone(),
        bridge: bridge.clone(),
        memory: Arc::clone(&memory),
        saver: Arc::clone(&saver),
        state_path: Some(state_path),
    };
    let link = Link {
        bridge: bridge.clone(),
        op_tx,
        memory,
        saver,
    };
    // Taken once, by the quit observer.
    let teardown = Rc::new(RefCell::new(Some((fleet, telemetry))));
    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            theme::install(cx);
            cx.on_app_quit(move |_| {
                if let Some((fleet, telemetry)) = teardown.borrow_mut().take() {
                    if let Err(failed) =
                        bridge.block_on_for(QUIT_LIMIT, async move { fleet.shutdown().await })
                    {
                        tracing::warn!(%failed, "the agents' teardown did not finish");
                    }
                    // Flushes the log file and the trace exporter.
                    drop(telemetry);
                }
                async {}
            })
            .detach();
            cx.set_global(catalog);
            cx.set_global(integrations);
            cx.set_global(settings::Editor::of(&link.saver.config()));
            // Settings › Plugins lists the official registry's plugins.
            cx.set_global(views::settings::plugins::RegistryFeed::Network);
            keymap::bind(cx);
            cx.set_menus(menus::menus());
            views::on_app_action(cx);
            let config = link.saver.config();
            let (look, left_out) = AppearanceLook::read(config.app.appearance.as_ref(), |name| {
                theme::font_installed(name, cx)
            });
            for sentence in left_out {
                tracing::warn!("{sentence}");
            }
            theme::apply(look, None, cx);
            theme::choose(
                config.ui.theme.unwrap_or_default(),
                cx.window_appearance(),
                None,
                cx,
            );
            let options = window_options(cx, &kept);
            let opened = cx.open_window(options, |window, cx| {
                theme::watch_system(window);
                let folder = workspace.clone();
                let first = cx.new(|cx| {
                    let mut session_view =
                        SessionView::new(Some(link), Some(events), facts, workspace, window, cx);
                    session_view.notices = notices;
                    session_view.set_run_folders(folders);
                    session_view
                });
                let shell = cx.new(|cx| {
                    let mut shell = Shell::new(Some(env), kept, window, cx);
                    shell.adopt_first(first, folder, window, cx);
                    shell
                });
                cx.new(|cx| Root::new(shell, window, cx))
            });
            match opened {
                // Closing the window ends the app.
                Ok(window) => {
                    let main = window.window_id();
                    cx.on_window_closed(move |cx, closed| {
                        if closed == main {
                            cx.quit();
                        }
                    })
                    .detach();
                }
                Err(e) => {
                    tracing::error!("open window: {e}");
                    cx.quit();
                    return;
                }
            }
            cx.activate(true);
            // With notifications on, macOS is asked now, so the first real
            // notification is never the one that asks (`authorization`).
            if notifying {
                authorization::refresh(cx);
            }
        });
    Ok(())
}
