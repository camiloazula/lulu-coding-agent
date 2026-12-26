//! An install from the Plugins page, in its two steps: **Install** fetches the
//! plugin and reads it, the page shows what installing it would do, and the
//! **Install** under that installs it. A plan that is let go (**Cancel**,
//! `esc`, its panel or the sheet closed, another session in front, another
//! install) takes what was fetched with it.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    px, AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, TestSupportExt as _,
};
use lulu_sdk::capabilities::plugins::install::{
    self, AddReport, InstallError, PrepareRequest, Prepared,
};
use lulu_sdk::capabilities::plugins::ops::Command;
use lulu_sdk::capabilities::plugins::{PluginsConfigExt as _, Roots, Scope, Source};

use super::{Report, ADD_KEY, PLAN_LINE_ID};
use crate::bridge::Failed;
use crate::theme::{space, Tokens};
use crate::views::settings::kit::{self, ButtonPurpose, Tone};
use crate::views::settings::SettingsSheet;

/// An install, by where it was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Install {
    /// From the Add panel.
    Typed,
    /// From the registry's row of this name.
    Offered(String),
}

#[derive(Debug)]
enum InstallStep {
    /// Being fetched and read.
    Fetching(Install),
    /// Shown, and waiting for a yes.
    Asking {
        what: Install,
        prepared: Box<Prepared>,
    },
    /// Being installed.
    Applying(Install),
}

/// Where an install stands.
#[derive(Debug, Default)]
pub(super) struct Installing {
    step: Option<InstallStep>,
    /// Which fetch is the latest: the answer to an earlier one is dropped,
    /// with what it fetched.
    fetch: u64,
}

impl Installing {
    /// Begin fetching for `what`, letting go of a plan that was shown. `None`
    /// while a fetch or an install runs; else which fetch this is.
    fn start(&mut self, what: Install) -> Option<u64> {
        if matches!(
            self.step,
            Some(InstallStep::Fetching(_) | InstallStep::Applying(_))
        ) {
            return None;
        }
        self.fetch += 1;
        self.step = Some(InstallStep::Fetching(what));
        Some(self.fetch)
    }

    /// Show `prepared`, the answer to the fetch `fetch`, if it is still
    /// waited for.
    fn show(&mut self, fetch: u64, prepared: Prepared) {
        if let Some(what) = self.fetched(fetch) {
            self.step = Some(InstallStep::Asking {
                what,
                prepared: Box::new(prepared),
            });
        }
    }

    /// The fetch `fetch` ended: what it was for, if it is still waited for.
    fn fetched(&mut self, fetch: u64) -> Option<Install> {
        match self.step.take() {
            Some(InstallStep::Fetching(what)) if fetch == self.fetch => Some(what),
            step => {
                self.step = step;
                None
            }
        }
    }

    /// Take the plan shown, to install it: the one the fetch `fetch` brought.
    fn take_shown(&mut self, fetch: u64) -> Option<Box<Prepared>> {
        match self.step.take() {
            Some(InstallStep::Asking { what, prepared }) if fetch == self.fetch => {
                self.step = Some(InstallStep::Applying(what));
                Some(prepared)
            }
            step => {
                self.step = step;
                None
            }
        }
    }

    /// The install being applied ended: what it was for.
    fn applied(&mut self) -> Option<Install> {
        match self.step.take() {
            Some(InstallStep::Applying(what)) => Some(what),
            step => {
                self.step = step;
                None
            }
        }
    }

    /// Let go of a fetch or a plan `chosen` picks: what it fetched goes with
    /// it. An install being applied is not stopped. `true` when one went.
    fn cancel_if(&mut self, chosen: impl Fn(&Install) -> bool) -> bool {
        let goes = match &self.step {
            Some(InstallStep::Fetching(what) | InstallStep::Asking { what, .. }) => chosen(what),
            Some(InstallStep::Applying(_)) | None => false,
        };
        if goes {
            self.step = None;
        }
        goes
    }

    /// Let go of a fetch or a plan, whatever it is for.
    pub(super) fn cancel(&mut self) -> bool {
        self.cancel_if(|_| true)
    }

    /// Let go of the Add panel's: the panel is closing or changes.
    pub(super) fn cancel_typed(&mut self) {
        self.cancel_if(|what| *what == Install::Typed);
    }

    /// Let go of a registry row's: the registry is read again.
    pub(super) fn cancel_offered(&mut self) {
        self.cancel_if(|what| matches!(what, Install::Offered(_)));
    }

    /// What the button that asked for `what` says while it is under way.
    pub(super) fn busy_words(&self, what: &Install) -> Option<&'static str> {
        match &self.step {
            Some(InstallStep::Fetching(running)) if running == what => Some("Fetching…"),
            Some(InstallStep::Applying(running)) if running == what => Some("Installing…"),
            _ => None,
        }
    }

    /// The plan shown for `what`, and which fetch brought it.
    fn shown(&self, what: &Install) -> Option<(u64, &Prepared)> {
        match &self.step {
            Some(InstallStep::Asking {
                what: asked,
                prepared,
            }) if asked == what => Some((self.fetch, prepared)),
            _ => None,
        }
    }

    /// Whether a plan is shown for `what`.
    pub(super) fn asks(&self, what: &Install) -> bool {
        self.shown(what).is_some()
    }
}

impl SettingsSheet {
    /// Fetch what the Add panel's text names (`enter` in the box, and
    /// Install), to show what installing it would do.
    pub(in crate::views::settings) fn plugins_install_typed(&mut self, cx: &mut Context<Self>) {
        let text = self.plugins_typed(ADD_KEY, cx);
        match Source::parse(&text) {
            Ok(source) => {
                let scope = self.plugins_scope(cx);
                self.plugins_fetch(Install::Typed, source, scope, cx);
            }
            Err(why) => {
                self.plugins.installing.cancel_typed();
                self.plugins.report = Some(Report::Refused(why.to_string()));
                cx.notify();
            }
        }
    }

    /// Fetch the registry's plugin `name`, to install globally. It is asked for
    /// by its name, so every rule of the registry holds for it.
    pub(super) fn plugins_install_offered(&mut self, name: &str, cx: &mut Context<Self>) {
        let source = Source::Name {
            name: name.to_owned(),
            tag: None,
        };
        self.plugins_fetch(Install::Offered(name.to_owned()), source, Scope::Global, cx);
    }

    /// Show `prepared` as the Add panel's plan, or the registry row's of
    /// `offered`, as a fetch that ended would: a test prepares it in folders
    /// of its own, so no test installs into the Lulu home.
    #[cfg(test)]
    pub(in crate::views::settings) fn show_plan(
        &mut self,
        offered: Option<&str>,
        prepared: Prepared,
        cx: &mut Context<Self>,
    ) {
        let what = offered.map_or(Install::Typed, |name| Install::Offered(name.to_owned()));
        if let Some(fetch) = self.plugins.installing.start(what) {
            self.plugins_fetched(fetch, Ok(Ok(prepared)), cx);
        }
    }

    /// Fetch and read `source` off this thread. Nothing of the plugin runs and
    /// no plugin folder changes.
    fn plugins_fetch(
        &mut self,
        what: Install,
        source: Source,
        scope: Scope,
        cx: &mut Context<Self>,
    ) {
        if self.refuse_while_busy(cx) {
            return;
        }
        let Some(fetch) = self.plugins.installing.start(what) else {
            return;
        };
        self.plugins.report = None;
        let config = self.backend.saver.config();
        let roots = Roots::lulu(&self.skills_at(cx).folders);
        let registry = self.registry_url();
        // Its hooks are probed in the sandbox, as they run in a session.
        let sandbox = lulu_sdk::capabilities::io::sandbox::Settings::from_config(&config);
        let pins = config.plugins_trusted_pins();
        let work = self.backend.bridge.run(async move {
            install::prepare(PrepareRequest {
                source: &source,
                registry: &registry,
                roots: &roots,
                scope,
                force: false,
                sandbox: Some(&sandbox),
                pins: &pins,
            })
            .await
        });
        // A sheet that is gone by then takes nothing, and the fetched copy
        // goes with the answer.
        cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |settings, cx| {
                settings.plugins_fetched(fetch, outcome, cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// A fetch ended: show the plan, or why there is none.
    fn plugins_fetched(
        &mut self,
        fetch: u64,
        outcome: Result<Result<Prepared, InstallError>, Failed>,
        cx: &mut Context<Self>,
    ) {
        let why = match outcome {
            Ok(Ok(prepared)) => {
                self.plugins.installing.show(fetch, prepared);
                cx.notify();
                return;
            }
            Ok(Err(why)) => why.to_string(),
            Err(failed) => failed.to_string(),
        };
        if self.plugins.installing.fetched(fetch).is_some() {
            self.plugins.report = Some(Report::Refused(why));
            cx.notify();
        }
    }

    /// **Install** under a plan: the yes to the question shown with it. The
    /// plugin is put in its folder off this thread.
    fn plugins_apply(&mut self, fetch: u64, cx: &mut Context<Self>) {
        if self.refuse_while_busy(cx) {
            return;
        }
        let Some(prepared) = self.plugins.installing.take_shown(fetch) else {
            return;
        };
        let secret_env = self.backend.saver.config().secret_env_vars();
        let consent = prepared.plan().agreed_by_answer();
        let work = self
            .backend
            .bridge
            .run(async move { prepared.apply(consent, &secret_env).await });
        // The page is held until the install ends, even when it is closed
        // meanwhile: a plugin that landed still reloads the agent.
        let page = cx.entity();
        cx.spawn(async move |_, cx| {
            let outcome = work.await;
            page.update(cx, |settings, cx| settings.plugins_installed(outcome, cx));
        })
        .detach();
        cx.notify();
    }

    /// An install ended: show its report, and when a plugin landed, read the
    /// folders again and rebuild the agent.
    fn plugins_installed(
        &mut self,
        outcome: Result<Result<AddReport, InstallError>, Failed>,
        cx: &mut Context<Self>,
    ) {
        let typed = self.plugins.installing.applied() == Some(Install::Typed);
        match outcome {
            Ok(Ok(report)) => {
                if typed {
                    self.plugins_clear(ADD_KEY);
                }
                self.plugins.report = Some(Report::Added {
                    lines: report.lines(),
                    failed: report.failed(),
                });
                self.plugins_run(Command::Reload, cx);
            }
            Ok(Err(why)) => self.plugins.report = Some(Report::Refused(why.to_string())),
            Err(failed) => self.plugins.report = Some(Report::Refused(failed.to_string())),
        }
        self.plugins.forget();
        cx.notify();
    }

    /// The plan shown for `what`: its lines, its question, **Install** and
    /// **Cancel**.
    pub(super) fn plugins_plan(
        &self,
        what: &Install,
        tokens: &Tokens,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (fetch, prepared) = self.plugins.installing.shown(what)?;
        let plan = prepared.plan();
        let lines = plan.lines().into_iter().enumerate().map(|(at, line)| {
            let tone = if line.warns { Tone::Err } else { Tone::Muted };
            kit::note((PLAN_LINE_ID, at), line.text, tone, tokens)
        });
        let install = kit::button(
            "plugin-plan-install",
            "Install",
            ButtonPurpose::Primary,
            tokens,
            cx.listener(move |settings, _, _, cx| settings.plugins_apply(fetch, cx)),
        );
        let cancel = kit::button(
            "plugin-plan-cancel",
            "Cancel",
            ButtonPurpose::Plain,
            tokens,
            cx.listener(|settings, _, _, cx| {
                settings.plugins.installing.cancel();
                cx.notify();
            }),
        );
        Some(
            v_flex()
                .id("plugin-plan")
                .test_support()
                .gap(px(2.))
                .children(lines)
                .child(kit::note(
                    "plugin-plan-question",
                    plan.question(),
                    Tone::Text,
                    tokens,
                ))
                .child(
                    h_flex()
                        .gap(px(space::SMALL))
                        .pt(px(space::SMALL))
                        .child(install)
                        .child(cancel),
                )
                .into_any_element(),
        )
    }
}
