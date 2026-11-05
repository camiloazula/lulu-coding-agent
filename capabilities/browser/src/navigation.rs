//! What the browser does with every document the page asks for.
//!
//! The permission gate judges the address `browser_navigate` is asked to open.
//! A page then goes on to other addresses by itself: an HTTP redirect, a
//! script's `location`, a `<meta http-equiv="refresh">`, a link a
//! `browser_click` follows, a frame. Each of those is a request for a
//! document, and each is judged here, with the URL guard (`url::judge`, the
//! one the gate reads a fetch with) and the same directories, before Chrome
//! sends it. A finding fails the request, the tool result says which address
//! was refused and why (the guard's reason), and nothing is asked: a redirect
//! cannot ask.
//!
//! The mechanism is the `DevTools` `Fetch` domain: the page's requests for a
//! `Document` are paused at the request stage, [`NavigationGuard::decide`]
//! answers continue or fail, and [`install`] runs that for each paused request.
//! The decision is a plain function of the address and what the model asked
//! for, so it is tested without Chrome.
//!
//! **What is judged.** Documents: the page, a redirect hop, a script's
//! navigation, a click's, a same-site frame's. **What is not.** Subresources
//! (images, scripts, stylesheets, `fetch` and `XMLHttpRequest`): the model reads
//! the page as text through `browser_snapshot`, not what these return, and
//! pausing every subresource would slow every page. A popup window
//! (`window.open`) and a cross-site frame, which Chrome runs in a process and a
//! target of its own, are other targets that no tool reads (a snapshot is the
//! page's own text, a frame's is not in it).
//!
//! **What the model asked for is not judged again.** The gate judged it, and
//! asked about it when it had a finding, before the tool ran. The first
//! document request that is that address passes. Where the user allowed a
//! local host (a dev server on `localhost:3000`, allowed once or for the
//! session), the pages that host serves pass too: a link on the dev server
//! to another of its pages is not a question each time. Only that local-address
//! finding is waived, and only for that host: a password in the address, a
//! scheme that is not the web, and every other host are judged as ever.

use std::collections::HashSet;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use capabilities_core::guard_paths::{
    describe_findings, judge_address, shown_address, workspace_guard_paths,
};
use capabilities_core::pinned_local_host;
use chromiumoxide::cdp::browser_protocol::fetch::{
    ContinueRequestParams, EnableParams, EventRequestPaused, FailRequestParams, RequestPattern,
    RequestStage,
};
use chromiumoxide::cdp::browser_protocol::network::{ErrorReason, ResourceType};
use chromiumoxide::error::CdpError;
use chromiumoxide::page::Page;
use futures::StreamExt;
use milo_guards::url as guard_url;
use milo_guards::Finding;
use model::RiskFinding;

/// How long a click waits for a refusal to be recorded when it may have
/// started a navigation: the request is paused and answered within
/// milliseconds, and a click that navigates nowhere costs this much at most.
pub(crate) const NAVIGATION_SETTLE: Duration = Duration::from_millis(100);

/// A document request that was refused: the address as a refusal may show it
/// (never its user-info, query or fragment) and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) address: String,
    pub(crate) reason: String,
}

impl Refusal {
    /// What the tool result says.
    pub(crate) fn message(&self) -> String {
        format!("blocked a navigation to {}: {}", self.address, self.reason)
    }
}

/// What to do with a paused document request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Verdict {
    Continue,
    Refuse(Refusal),
}

#[derive(Default)]
struct State {
    /// The address the model asked for, until its first request has passed.
    asked: Option<String>,
    /// The hosts (as the guard reads them) the user allowed a navigation to
    /// whose finding was `local_address` alone, and that name a place:
    /// whatever `pinned_local_host` accepts. That is `localhost` and names under
    /// `.localhost`, and every IP literal the guard calls local, a LAN address
    /// (`192.168.1.10`), `0.0.0.0` and `[::ffff:7f00:1]` included, not only
    /// loopback.
    local_hosts: HashSet<String>,
    /// Refusals nobody has been told about yet.
    refused: Vec<Refusal>,
}

/// One session's judgement of the documents its page asks for. The page's
/// interception task and the tools share it.
pub(crate) struct NavigationGuard {
    state: Mutex<State>,
    /// The session's workspace folders, which the guard places a `file:`
    /// address against (never reachable here, see [`Self::decide`]; the
    /// directories are the gate's, built in one place).
    workspace: Arc<[PathBuf]>,
}

impl NavigationGuard {
    pub(crate) fn new(workspace: Arc<[PathBuf]>) -> Self {
        Self {
            state: Mutex::new(State::default()),
            workspace,
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The model asked for `address` (a call the gate allowed): its first
    /// request passes unjudged, and when the gate asked about it only because
    /// it is a local address the user allowed, that host is trusted for the
    /// session's pages.
    pub(crate) fn expect(&self, address: &str) {
        let paths = workspace_guard_paths(&self.workspace);
        let risks = risks(&judge_address(address, &paths));
        let mut state = self.state();
        state.asked = comparable(address);
        if let Some(host) = pinned_local_host(&risks) {
            state.local_hosts.insert(host.to_string());
        }
    }

    /// The first request for the address the model asked for did not happen
    /// (the navigation failed before it, or never started): forget it, so no
    /// later request is taken for it.
    pub(crate) fn forget_expected(&self) {
        self.state().asked = None;
    }

    /// Whether the document at `request_url` may be requested.
    ///
    /// In this order: an address the browser capability never opens (a scheme
    /// that is not `http` or `https`, a link-local or metadata address, a name
    /// under `.internal`) is refused whatever anyone allowed, as the tool has
    /// always refused it; the address the model asked for passes (once); then
    /// the URL guard judges the rest, and a finding refuses it, bar the
    /// local-address finding of a host the user allowed.
    pub(crate) fn decide(&self, request_url: &str) -> Verdict {
        let refuse = |reason: String| {
            Verdict::Refuse(Refusal {
                address: shown_address(request_url),
                reason,
            })
        };
        if let Err(message) = crate::validate_url(request_url) {
            return refuse(message);
        }
        let mut state = self.state();
        if state.asked.is_some() && state.asked == comparable(request_url) {
            state.asked = None;
            return Verdict::Continue;
        }
        let paths = workspace_guard_paths(&self.workspace);
        let findings: Vec<Finding<guard_url::Rule>> = judge_address(request_url, &paths)
            .into_iter()
            .filter(|found| !is_allowed_local(found, &state.local_hosts))
            .collect();
        if findings.is_empty() {
            Verdict::Continue
        } else {
            refuse(describe_findings(&findings))
        }
    }

    /// Note a refusal for the tool call that reports it.
    pub(crate) fn record(&self, refusal: Refusal) {
        self.state().refused.push(refusal);
    }

    /// The refusals not yet reported, now reported.
    pub(crate) fn take_refusals(&self) -> Vec<Refusal> {
        std::mem::take(&mut self.state().refused)
    }

    /// The tool result for refusals taken: each address and why, or `None`.
    pub(crate) fn refusal_message(refusals: &[Refusal]) -> Option<String> {
        (!refusals.is_empty()).then(|| {
            refusals
                .iter()
                .map(Refusal::message)
                .collect::<Vec<_>>()
                .join("; ")
        })
    }

    /// Wait until a refusal has been recorded, at most `limit`: a click that
    /// followed a link finds its refusal here instead of on the next call.
    pub(crate) async fn wait_for_refusal(&self, limit: Duration) {
        let step = Duration::from_millis(10);
        let mut waited = Duration::ZERO;
        while waited < limit && self.state().refused.is_empty() {
            tokio::time::sleep(step).await;
            waited += step;
        }
    }
}

/// The findings as the gate's questions carry them, so the one function that
/// says which host a session rule would pin reads them the same way.
fn risks(findings: &[Finding<guard_url::Rule>]) -> Vec<RiskFinding> {
    findings
        .iter()
        .map(|found| RiskFinding {
            rule: found.rule.name().to_string(),
            reason: found.reason.clone(),
            target: found.target.clone(),
            instead: found.instead.clone(),
        })
        .collect()
}

/// Whether `found` is the local-address finding of a host in `local_hosts`.
fn is_allowed_local(found: &Finding<guard_url::Rule>, local_hosts: &HashSet<String>) -> bool {
    found.rule == guard_url::Rule::LocalAddress
        && found
            .target
            .as_deref()
            .is_some_and(|host| local_hosts.contains(host))
}

/// `address` as Chrome reports it for a request, for comparing: no fragment
/// (never sent) and no user-info (Chrome keeps it out of the request).
fn comparable(address: &str) -> Option<String> {
    let mut parsed = ::url::Url::parse(address).ok()?;
    parsed.set_fragment(None);
    let _ = parsed.set_username("");
    let _ = parsed.set_password(None);
    Some(parsed.to_string())
}

/// Start judging the documents `page` asks for: every request for a `Document`
/// is paused, decided by `guard` and continued or failed, in the page's own
/// task. Called on a new page, before it loads anything.
///
/// This fails closed. A request is paused until it is answered, so an
/// interception that cannot be installed is an error and the page is not used;
/// a task that stops (the page is gone) answers nothing more, and a decision
/// that panics is a refusal.
///
/// # Errors
/// The `DevTools` error that kept the interception from being installed.
pub(crate) async fn install(page: &Page, guard: Arc<NavigationGuard>) -> Result<(), CdpError> {
    let mut paused = page.event_listener::<EventRequestPaused>().await?;
    page.execute(
        EnableParams::builder()
            .pattern(
                RequestPattern::builder()
                    .url_pattern("*")
                    .resource_type(ResourceType::Document)
                    .request_stage(RequestStage::Request)
                    .build(),
            )
            .build(),
    )
    .await?;
    let page = page.clone();
    tokio::spawn(async move {
        while let Some(event) = paused.next().await {
            let id = event.request_id.clone();
            let verdict =
                std::panic::catch_unwind(AssertUnwindSafe(|| guard.decide(&event.request.url)))
                    .unwrap_or_else(|_| {
                        Verdict::Refuse(Refusal {
                            address: shown_address(&event.request.url),
                            reason: "the check of this address failed".to_string(),
                        })
                    });
            // An answer that cannot be sent (the page is closing) leaves the
            // request paused, which no page survives to see.
            match verdict {
                Verdict::Continue => {
                    let _ = page.execute(ContinueRequestParams::new(id)).await;
                }
                Verdict::Refuse(refusal) => {
                    guard.record(refusal);
                    let _ = page
                        .execute(FailRequestParams::new(id, ErrorReason::BlockedByClient))
                        .await;
                }
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const METADATA: &str = "http://169.254.169.254/latest/meta-data/";
    const ORACLE: &str = "http://192.0.0.192/";
    const AZURE: &str = "http://168.63.129.16/";
    const ENGINE: &str = "http://localhost:9090/";

    fn guard() -> NavigationGuard {
        NavigationGuard::new(Arc::from(Vec::<PathBuf>::new()))
    }

    fn refused(guard: &NavigationGuard, address: &str) -> Refusal {
        match guard.decide(address) {
            Verdict::Refuse(refusal) => refusal,
            Verdict::Continue => panic!("{address} must be refused"),
        }
    }

    /// Every way a page reaches another address is a document request to this
    /// one function: a redirect, a script, a meta refresh, a click, a frame. A
    /// page the model opened on a public site is refused each of these
    /// addresses, with the guard's reason and the address, never a password.
    #[test]
    fn a_page_on_a_public_site_is_refused_the_addresses_the_guard_finds_something_in() {
        let guard = guard();
        guard.expect("https://example.com/");
        assert_eq!(guard.decide("https://example.com/"), Verdict::Continue);
        for (address, shown, reason) in [
            (ORACLE, ORACLE, "(192.0.0.192)"),
            (AZURE, AZURE, "(168.63.129.16)"),
            (ENGINE, ENGINE, "your own machine"),
            (
                "http://127.0.0.1:3000/x",
                "http://127.0.0.1:3000/x",
                "your own machine",
            ),
            (
                "http://[::1]:5173/",
                "http://[::1]:5173/",
                "your own machine",
            ),
            (
                "http://2130706433/",
                "http://127.0.0.1/",
                "your own machine",
            ),
            (
                "http://192.168.1.10/admin",
                "http://192.168.1.10/admin",
                "your own network",
            ),
            (
                "http://me:hunter2@example.com/a?token=s3cret#frag",
                "http://example.com/a",
                "password",
            ),
            ("file:///etc/passwd", "file:///etc/passwd", "file"),
            ("ftp://example.com/x", "ftp://example.com/x", "ftp"),
            ("chrome://settings", "chrome://settings", "chrome"),
        ] {
            let refusal = refused(&guard, address);
            assert_eq!(refusal.address, shown, "{address}");
            assert!(
                refusal.reason.contains(reason),
                "{address}: {}",
                refusal.reason
            );
            let said = refusal.message();
            assert!(
                !said.contains("hunter2") && !said.contains("s3cret"),
                "{address}: {said}"
            );
        }
        // An address that cannot be read is refused, and not echoed.
        let refusal = refused(&guard, "http://[::1");
        assert_eq!(refusal.address, "an address that could not be read");
        assert!(!refusal.reason.is_empty());
        refused(&guard, "");
    }

    /// What the browser capability has always refused it still refuses, with
    /// its own words, whatever anyone allowed: the metadata addresses and the
    /// `.internal` names.
    #[test]
    fn the_metadata_and_internal_blocks_stay_and_are_not_waived() {
        let guard = guard();
        for host in [
            "http://169.254.169.254/",
            "http://169.254.0.1/",
            "http://[fe80::1]/",
            "http://[fd00:ec2::254]/",
            "http://100.100.100.200/",
            "http://metadata.google.internal/",
            "https://vault.corp.internal/",
        ] {
            let refusal = refused(&guard, host);
            assert!(refusal.reason.contains("metadata"), "{host}: {refusal:?}");
        }
        // Even a user who allowed it for the model's own navigation gets the
        // tool's refusal first (the tool refuses before it runs), and a hop to
        // it later is refused.
        guard.expect(METADATA);
        refused(&guard, "http://169.254.169.254/other");
    }

    /// Public addresses are not asked about, in any shape a redirect takes.
    #[test]
    fn public_addresses_pass() {
        let guard = guard();
        guard.expect("https://example.com/");
        guard.decide("https://example.com/");
        for address in [
            "https://example.com/login?next=%2F",
            "http://example.com:8080/",
            "https://docs.rs/url/latest/url/",
            "https://sub.example.org/#anchor",
            "http://8.8.8.8/",
        ] {
            assert_eq!(guard.decide(address), Verdict::Continue, "{address}");
        }
    }

    /// The address the model asked for passes once, then is judged like any
    /// other: the gate asked about it, so the browser does not ask twice, but
    /// a page that sends the browser back to it later is a redirect.
    #[test]
    fn the_address_the_model_asked_for_passes_once() {
        let guard = guard();
        guard.expect("https://me:pw@example.com/start#top");
        // Chrome sends neither the user-info nor the fragment.
        assert_eq!(guard.decide("https://example.com/start"), Verdict::Continue);
        assert_eq!(guard.decide("https://example.com/start"), Verdict::Continue);
        // It was public anyway. With a finding, the first request passes and
        // the second does not.
        guard.expect(ORACLE);
        assert_eq!(
            guard.decide(ORACLE),
            Verdict::Continue,
            "allowed by the gate"
        );
        refused(&guard, ORACLE);
        // A request for another address never uses the allowance up.
        guard.expect(ORACLE);
        refused(&guard, AZURE);
        assert_eq!(guard.decide(ORACLE), Verdict::Continue);
        // A navigation that never started forgets what it expected.
        guard.expect(ORACLE);
        guard.forget_expected();
        refused(&guard, ORACLE);
    }

    /// A user who allowed a local host (a dev server) is not asked about its
    /// pages: they are the same host. The waiver is that finding for that
    /// host only.
    #[test]
    fn a_local_host_the_user_allowed_serves_its_own_pages() {
        let guard = guard();
        guard.expect("http://localhost:3000/");
        assert_eq!(guard.decide("http://localhost:3000/"), Verdict::Continue);
        for address in [
            "http://localhost:3000/about",
            "http://localhost:3000/login?next=/",
            // The session rule covers any port of the host, so does this.
            "http://localhost:9090/",
            "http://LOCALHOST:3000/x",
        ] {
            assert_eq!(guard.decide(address), Verdict::Continue, "{address}");
        }
        // Not another host, even one that is the same machine, and not another
        // finding on the allowed one.
        for address in [
            "http://127.0.0.1:3000/",
            "http://[::1]:3000/",
            ORACLE,
            METADATA,
            "http://me:pw@localhost:3000/",
            "file:///etc/passwd",
        ] {
            refused(&guard, address);
        }
    }

    /// Every host `pinned_local_host` accepts is allowed host-wide once the
    /// navigation to it was: a LAN address, `0.0.0.0` and an IPv4 inside an IPv6
    /// literal as much as loopback. Another host of the same machine is not.
    #[test]
    fn every_pinned_local_host_is_trusted_host_wide() {
        for (asked, same, other) in [
            (
                "http://192.168.1.10:3000/",
                "http://192.168.1.10:8080/x",
                "http://192.168.1.11/",
            ),
            (
                "http://0.0.0.0:3000/",
                "http://0.0.0.0:9/",
                "http://127.0.0.1:3000/",
            ),
            (
                "http://[::ffff:7f00:1]:3000/",
                "http://[::ffff:7f00:1]/x",
                "http://[::1]:3000/",
            ),
            (
                "http://app.localhost:3000/",
                "http://app.localhost:81/",
                "http://localhost:3000/",
            ),
        ] {
            let guard = guard();
            guard.expect(asked);
            assert_eq!(guard.decide(asked), Verdict::Continue, "{asked}");
            assert_eq!(guard.decide(same), Verdict::Continue, "{same}");
            refused(&guard, other);
        }
    }

    /// An address spelled another way is the same host to the guard, so the
    /// allowance follows the host and not the text (a spelling the guard cannot
    /// read in one way, `2130706433`, carries a second finding and allows
    /// nothing, as it gets no session rule); and a name that is not
    /// pinned to an address is never trusted beyond the one request.
    #[test]
    fn the_allowance_follows_the_host_the_guard_reads() {
        let guard = guard();
        guard.expect("http://[::1]:3000/");
        assert_eq!(guard.decide("http://[::1]:8080/x"), Verdict::Continue);
        assert_eq!(guard.decide("http://[0:0:0:0:0:0:0:1]/"), Verdict::Continue);
        refused(&guard, "http://127.0.0.1:3000/");
        refused(&guard, "http://localhost:3000/");

        let guard = self::guard();
        guard.expect("http://2130706433:3000/");
        refused(&guard, "http://127.0.0.1:3000/x");

        let guard = self::guard();
        // `nip.io` answers with the address it is asked for: a local address to
        // the guard and the metadata service on the wire.
        guard.expect("http://169.254.169.254.nip.io/");
        assert_eq!(
            guard.decide("http://169.254.169.254.nip.io/"),
            Verdict::Continue,
            "the one request the user allowed"
        );
        refused(&guard, "http://169.254.169.254.nip.io/again");
        refused(&guard, "http://10.0.0.5.nip.io/");
    }

    /// A public navigation trusts nothing, and one that had two findings is not
    /// a local-host allowance.
    #[test]
    fn only_a_sole_local_address_finding_is_an_allowance() {
        let guard = guard();
        guard.expect("https://example.com/");
        refused(&guard, "http://localhost:3000/");
        guard.expect("http://me:pw@localhost:3000/");
        refused(&guard, "http://localhost:3000/again");
    }

    #[test]
    fn refusals_are_reported_once_and_in_the_tools_words() {
        let guard = guard();
        assert_eq!(
            NavigationGuard::refusal_message(&guard.take_refusals()),
            None
        );
        let Verdict::Refuse(first) = guard.decide(ORACLE) else {
            panic!("refused");
        };
        guard.record(first);
        guard.record(Refusal {
            address: "http://localhost:9090/".into(),
            reason: "fetches your own machine (localhost)".into(),
        });
        let taken = guard.take_refusals();
        assert_eq!(taken.len(), 2);
        let said = NavigationGuard::refusal_message(&taken).expect("a message");
        assert!(
            said.starts_with("blocked a navigation to http://192.0.0.192/: "),
            "{said}"
        );
        assert!(
            said.contains("; blocked a navigation to http://localhost:9090/"),
            "{said}"
        );
        assert!(guard.take_refusals().is_empty(), "reported once");
    }

    #[tokio::test(start_paused = true)]
    async fn a_click_waits_for_a_refusal_only_as_long_as_the_limit() {
        let guard = guard();
        let waited = tokio::time::Instant::now();
        guard.wait_for_refusal(NAVIGATION_SETTLE).await;
        assert!(waited.elapsed() >= NAVIGATION_SETTLE, "nothing came");
        assert!(waited.elapsed() < NAVIGATION_SETTLE * 2);

        guard.record(Refusal {
            address: "http://x/".into(),
            reason: "r".into(),
        });
        let waited = tokio::time::Instant::now();
        guard.wait_for_refusal(NAVIGATION_SETTLE).await;
        assert!(
            waited.elapsed().is_zero(),
            "a refusal that is there ends the wait"
        );
    }
}
