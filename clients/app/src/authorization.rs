//! What macOS allows Lulu to post (`app.md` §10, §13).
//!
//! gpui asks for the permission inside its first notification and drops that
//! notification, so the app asks by itself, early: at launch (with the
//! Notifications switch on), when the switch is turned on, and from the
//! Settings row's button. Nothing else asks: macOS puts its prompt in front
//! again each time it is asked while the person has not answered, so asking
//! whenever Settings opens or the app comes to the front would be a prompt on
//! every focus; those only redraw the last answer. The only call made is
//! `requestAuthorization`: once the person has answered, macOS does not ask
//! again and just reports the answer. (`getNotificationSettings` hands its
//! handler a raw pointer that only `unsafe` can read, and the workspace forbids
//! `unsafe`; so is the error `requestAuthorization` may hand back, which is
//! only looked at for being there.)
//!
//! [`Authorization`] is a plain enum the Settings row renders; the platform
//! calls are the small `platform` module below, with a stub off macOS.

use gpui_kit::{App, Global};

/// What macOS says about Lulu's notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Authorization {
    /// Not running from an app bundle (`cargo run`): the system has no
    /// notifications to give.
    NoBundle,
    /// The person allowed them.
    Allowed,
    /// The person refused them, or turned them off in System Settings.
    TurnedOff,
    /// macOS has not been asked yet in this launch (the switch is off, or the
    /// answer has not come).
    Unknown,
    /// macOS answered with an error and no decision: seen with the prompt
    /// raised and the answer withheld. What it means is unconfirmed, so the
    /// row offers to ask again and the pane to decide in.
    Errored,
}

/// The last answer macOS gave, and whether a question is out.
#[derive(Debug, Default)]
struct Standing {
    answered: Option<Authorization>,
    asking: bool,
}

impl Global for Standing {}

/// What macOS last said about Lulu's notifications.
#[must_use]
pub fn current(cx: &App) -> Authorization {
    let answered = cx.try_global::<Standing>().and_then(|s| s.answered);
    answered.unwrap_or_else(|| {
        if platform::bundle_id().is_some() {
            Authorization::Unknown
        } else {
            Authorization::NoBundle
        }
    })
}

/// Take `answer` as what macOS says now, and redraw what shows it.
pub fn settle(answer: Authorization, cx: &mut App) {
    tracing::info!(?answer, "what macOS allows Lulu to post");
    let standing = cx.default_global::<Standing>();
    standing.answered = Some(answer);
    standing.asking = false;
    cx.refresh_windows();
}

/// Ask macOS, and take its answer when it comes: the permission prompt the
/// first time, a quiet read of the answer after. A question already out is
/// not asked again. Only the places named at the top of this module call it.
pub fn refresh(cx: &mut App) {
    if platform::bundle_id().is_none() {
        return;
    }
    let standing = cx.default_global::<Standing>();
    if standing.asking {
        return;
    }
    standing.asking = true;
    let reply = platform::ask();
    cx.spawn(async move |cx| {
        let answer = reply.await.unwrap_or(Authorization::Unknown);
        cx.update(|cx| settle(answer, cx));
    })
    .detach();
}

/// Open System Settings on Lulu's notifications.
pub fn open_system_settings() {
    platform::open_system_settings();
}

#[cfg(target_os = "macos")]
mod platform {
    use std::sync::Mutex;

    use block2::RcBlock;
    use futures::channel::oneshot;
    use objc2::runtime::Bool;
    use objc2_foundation::{NSBundle, NSError};
    use objc2_user_notifications::{UNAuthorizationOptions, UNUserNotificationCenter};

    use super::Authorization;

    /// The bundle id of the running app, which only an app bundle has:
    /// `UNUserNotificationCenter` aborts the process without one, as gpui
    /// guards it too.
    pub(super) fn bundle_id() -> Option<String> {
        NSBundle::mainBundle()
            .bundleIdentifier()
            .map(|id| id.to_string())
    }

    /// Ask `UNUserNotificationCenter` for permission to alert; its answer
    /// comes on a thread of the system's.
    pub(super) fn ask() -> oneshot::Receiver<Authorization> {
        let (sender, receiver) = oneshot::channel();
        if bundle_id().is_none() {
            let _ = sender.send(Authorization::NoBundle);
            return receiver;
        }
        let reply = Mutex::new(Some(sender));
        let completion = RcBlock::new(move |granted: Bool, error: *mut NSError| {
            // The error is only looked at for being there: reading it would
            // need `unsafe`.
            let answer = if !error.is_null() {
                tracing::warn!("macOS returned an error to the notification permission request");
                Authorization::Errored
            } else if granted.as_bool() {
                Authorization::Allowed
            } else {
                Authorization::TurnedOff
            };
            if let Some(sender) = reply.lock().ok().and_then(|mut slot| slot.take()) {
                let _ = sender.send(answer);
            }
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .requestAuthorizationWithOptions_completionHandler(
                UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
                &completion,
            );
        receiver
    }

    /// Open System Settings › Notifications on this app's own row.
    pub(super) fn open_system_settings() {
        let Some(id) = bundle_id() else {
            return;
        };
        let pane =
            format!("x-apple.systempreferences:com.apple.Notifications-Settings.extension?id={id}");
        if let Err(error) = std::process::Command::new("open").arg(pane).spawn() {
            tracing::warn!(%error, "System Settings did not open");
        }
    }
}

/// There is no notification permission to ask for outside macOS.
#[cfg(not(target_os = "macos"))]
mod platform {
    use futures::channel::oneshot;

    use super::Authorization;

    pub(super) fn bundle_id() -> Option<String> {
        None
    }

    pub(super) fn ask() -> oneshot::Receiver<Authorization> {
        let (sender, receiver) = oneshot::channel();
        let _ = sender.send(Authorization::NoBundle);
        receiver
    }

    pub(super) fn open_system_settings() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outside_a_bundle_there_is_nothing_to_ask() {
        // The test binary is not an app bundle.
        assert_eq!(platform::bundle_id(), None);
        let mut answer = platform::ask();
        assert_eq!(answer.try_recv(), Ok(Some(Authorization::NoBundle)));
    }
}
