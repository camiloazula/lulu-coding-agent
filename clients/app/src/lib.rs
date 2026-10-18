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
pub mod boot;
pub mod bridge;
pub mod catalog;
pub mod clock;
pub mod composer;
pub mod conversation;
pub mod facts;
pub mod help;
pub mod inspector;
pub mod keymap;
pub mod menus;
pub mod palette;
pub mod popover;
pub mod popovers;
pub mod review;
pub mod sections;
pub mod sessions;
pub mod settings;
pub mod slash;
pub mod theme;
pub mod views;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::{Root, TitleBar};
use gpui_kit::{px, size, AppContext as _, Bounds, WindowAppearance, WindowBounds, WindowOptions};

use crate::bridge::Bridge;
use crate::views::{Link, Workspace};

/// The product's name, in the menu bar.
pub const APP_NAME: &str = "Lulu";

/// The window's first size, and the least it may be (`app.md` §7: 1100 px
/// wide at least).
pub const WINDOW_SIZE: (f32, f32) = (1280., 820.);
const MIN_SIZE: (f32, f32) = (1100., 640.);

/// How long starting the agent may take: the OS keyring may ask the person
/// to unlock it first.
const BOOT_LIMIT: Duration = Duration::from_mins(5);

/// How long quitting waits for the agent's teardown, which bounds itself
/// at five seconds (`boot::shutdown`).
const QUIT_LIMIT: Duration = Duration::from_secs(10);

/// The window's options: the title bar is transparent, so the sidebar runs
/// to the top edge and holds the window controls (§7).
pub fn window_options(cx: &gpui_kit::App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(WINDOW_SIZE.0), px(WINDOW_SIZE.1)),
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

/// Start the agent, then open the window over it. On macOS the app ends
/// inside [`gpui_kit::Application::run`] (the system's `terminate:` exits the
/// process), so everything that must happen on the way out happens in the
/// app's quit observer: whatever starts the quit (⌘Q, closing the window,
/// Dock › Quit, logging out), the agent is torn down first, within its
/// limit, and then the log is flushed.
pub fn run() -> anyhow::Result<()> {
    log_panics();
    boot::apply_home()?;
    let bridge = Bridge::new()?;
    let booted = match bridge.block_on_for(BOOT_LIMIT, boot::boot()) {
        Ok(booted) => booted?,
        Err(failed) => anyhow::bail!("the agent did not start: {failed}"),
    };
    let boot::Booted {
        op_tx,
        events,
        task,
        memory,
        workspace,
        facts,
        saver,
        integrations,
        catalog,
        notices,
        telemetry,
    } = booted;
    let events = bridge.forward(events, |event| event);
    let link = Link {
        bridge: bridge.clone(),
        op_tx,
        memory,
        saver,
    };
    // Taken once, by the quit observer.
    let teardown = Rc::new(RefCell::new(Some((task, telemetry))));
    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            if let Err(e) = theme::install(cx) {
                tracing::error!("theme: {e}");
            }
            cx.on_app_quit(move |_| {
                if let Some((task, telemetry)) = teardown.borrow_mut().take() {
                    if let Err(failed) = bridge.block_on_for(QUIT_LIMIT, boot::shutdown(task)) {
                        tracing::warn!(%failed, "the agent's teardown did not finish");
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
            keymap::bind(cx);
            cx.set_menus(menus::menus());
            views::on_app_action(cx);
            let system_dark = !matches!(
                cx.window_appearance(),
                WindowAppearance::Light | WindowAppearance::VibrantLight
            );
            let dark = settings::dark_for(
                link.saver.config().ui.theme.unwrap_or_default(),
                system_dark,
            );
            theme::set_dark(dark, None, cx);
            let options = window_options(cx);
            let opened = cx.open_window(options, |window, cx| {
                let workspace = cx.new(|cx| {
                    let mut ws =
                        Workspace::new(Some(link), Some(events), facts, workspace, window, cx);
                    ws.notices = notices;
                    ws
                });
                cx.new(|cx| Root::new(workspace, window, cx))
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
        });
    Ok(())
}
