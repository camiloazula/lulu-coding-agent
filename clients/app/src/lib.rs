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
pub mod conversation;
pub mod facts;
pub mod registration;
pub mod sessions;
pub mod theme;
pub mod views;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::{Root, TitleBar};
use gpui_kit::{
    px, size, AppContext as _, Bounds, KeyBinding, Menu, MenuItem, WindowAppearance, WindowBounds,
    WindowOptions,
};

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

gpui_kit::actions!(lulu, [Quit]);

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

/// Start the agent, then open the window over it. Returns when the app
/// quits, after the agent has torn down.
pub fn run() -> anyhow::Result<()> {
    boot::apply_home()?;
    let bridge = Bridge::new()?;
    let booted = bridge
        .block_on_for(BOOT_LIMIT, boot::boot())
        .ok_or_else(|| anyhow::anyhow!("the agent did not start"))??;
    let boot::Booted {
        op_tx,
        events,
        task,
        memory,
        workspace,
        facts,
        telemetry,
    } = booted;
    let events = bridge.forward(events, |event| event);
    let link = Link {
        bridge: bridge.clone(),
        op_tx,
        memory,
    };
    // Taken once, by whichever comes first: the window closing or ⌘Q.
    let task = Rc::new(RefCell::new(Some(task)));
    let stop_agent = move || {
        if let Some(task) = task.borrow_mut().take() {
            bridge.block_on_for(Duration::from_secs(10), boot::shutdown(task));
        }
    };
    gpui_kit::application()
        .with_assets(assets::AppAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            if let Err(e) = theme::install(cx) {
                tracing::error!("theme: {e}");
            }
            cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
            cx.set_menus(vec![Menu {
                name: APP_NAME.into(),
                items: vec![MenuItem::action(format!("Quit {APP_NAME}"), Quit)],
                disabled: false,
            }]);
            let quit_stop = stop_agent.clone();
            cx.on_action(move |_: &Quit, cx| {
                quit_stop();
                cx.quit();
            });
            let dark = !matches!(
                cx.window_appearance(),
                WindowAppearance::Light | WindowAppearance::VibrantLight
            );
            theme::set_dark(dark, None, cx);
            let options = window_options(cx);
            let opened = cx.open_window(options, |window, cx| {
                let workspace = cx.new(|cx| {
                    Workspace::new(Some(link), Some(events), facts, workspace, window, cx)
                });
                cx.new(|cx| Root::new(workspace, window, cx))
            });
            match opened {
                // Closing the window ends the app, after the agent stops.
                Ok(window) => {
                    let main = window.window_id();
                    cx.on_window_closed(move |cx, closed| {
                        if closed == main {
                            stop_agent();
                            cx.quit();
                        }
                    })
                    .detach();
                }
                Err(e) => {
                    tracing::error!("open window: {e}");
                    stop_agent();
                    cx.quit();
                    return;
                }
            }
            cx.activate(true);
        });
    drop(telemetry);
    Ok(())
}
