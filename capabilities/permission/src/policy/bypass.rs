//! What `Bypass` denies: the table of each guard's rules that it refuses.

use milo_guards::file;
use milo_guards::secrets;
use milo_guards::shell::Rule;
use milo_guards::url;
use milo_guards::Finding;

/// Whether `Bypass` denies a line with a finding of `rule`. Exhaustive on
/// purpose: a rule the guard learns is a compile error here until the table
/// says what `Bypass` does with it.
pub(super) const fn denies_in_bypass(rule: Rule) -> bool {
    match rule {
        Rule::WipeDisk
        | Rule::StopSystem
        | Rule::Delete
        | Rule::SystemSettings
        | Rule::SendSecret
        | Rule::DropData
        | Rule::DestroyResources => true,
        Rule::Elevated
        | Rule::RunDownloaded
        | Rule::GitDiscard
        | Rule::GitHistory
        | Rule::GitRemote
        | Rule::Overwrite
        | Rule::Permissions
        | Rule::RunInput
        | Rule::ReadSecret
        // A stop whose target is only known when it runs (`kill $pid`,
        // `lsof -ti:3000 | xargs kill`): an everyday line, so `Bypass` runs it.
        // `StopSystem` keeps the stops that are certain to hit a group or a
        // process the system needs.
        | Rule::StopUnknown
        | Rule::Unknown
        | Rule::Unreadable => false,
    }
}

/// Whether `Bypass` denies a fetch with a finding of `rule`: none does. A
/// fetch reads, it changes nothing, and `Bypass` promises never to
/// interrupt. Exhaustive for the same reason as [`denies_in_bypass`].
pub(super) const fn denies_url_in_bypass(rule: url::Rule) -> bool {
    match rule {
        url::Rule::LocalAddress
        | url::Rule::Metadata
        | url::Rule::Credentials
        | url::Rule::LocalFile
        | url::Rule::Scheme
        | url::Rule::Unreadable => false,
    }
}

/// Whether `Bypass` denies a file call with a finding of `rule`: none does.
/// A model writing outside the workspace is what the user chose `Bypass` to
/// allow (the shell's `Overwrite` runs there too), and `Bypass` promises never
/// to interrupt. Exhaustive for the same reason as [`denies_in_bypass`].
pub(super) const fn denies_file_in_bypass(rule: file::Rule) -> bool {
    match rule {
        file::Rule::ReadSecret
        | file::Rule::WriteOutside
        | file::Rule::WriteSensitive
        | file::Rule::WriteProtected
        | file::Rule::NetworkShare
        | file::Rule::Unreadable => false,
    }
}

/// Whether `Bypass` denies a `write` or `edit` whose text holds a finding of
/// `rule`: none does. Writing a key into a file is what `Bypass` was chosen to
/// allow, and it promises never to interrupt. Exhaustive for the same reason
/// as [`denies_in_bypass`].
pub(super) const fn denies_secret_in_bypass(rule: secrets::Rule) -> bool {
    match rule {
        secrets::Rule::PrivateKey
        | secrets::Rule::CloudKey
        | secrets::Rule::ApiKey
        | secrets::Rule::Jwt
        | secrets::Rule::BasicAuth
        | secrets::Rule::BearerToken
        | secrets::Rule::ConnectionString
        | secrets::Rule::UrlCredentials
        | secrets::Rule::GenericSecret
        | secrets::Rule::CreditCard
        | secrets::Rule::GovernmentId
        | secrets::Rule::Email
        | secrets::Rule::Phone
        | secrets::Rule::PublicIp => false,
    }
}

/// Whether a finding of `rule` in the text of a `write` or `edit` asks. A
/// credential does: the call is about to put a key in a file. Personal data
/// does not: an author's email in a manifest, a documentation address, a test
/// card number or a number in a fixture is what ordinary source holds, and a
/// question for each would teach the user to answer without reading (the
/// scrub of what reaches the model still replaces all of them). Exhaustive on
/// purpose: a rule the guard learns is a compile error here until this says
/// what a write does with it.
pub(super) const fn asks_in_text(rule: secrets::Rule) -> bool {
    match rule {
        secrets::Rule::PrivateKey
        | secrets::Rule::CloudKey
        | secrets::Rule::ApiKey
        | secrets::Rule::Jwt
        | secrets::Rule::BasicAuth
        | secrets::Rule::BearerToken
        | secrets::Rule::ConnectionString
        | secrets::Rule::UrlCredentials
        | secrets::Rule::GenericSecret => true,
        secrets::Rule::CreditCard
        | secrets::Rule::GovernmentId
        | secrets::Rule::Email
        | secrets::Rule::Phone
        | secrets::Rule::PublicIp => false,
    }
}

/// The refusal `Bypass` gives a call: `<reason> (<target>)` for each finding
/// of a rule `denies` says it denies, with what to do instead where the
/// guard says so, since the model reads the refusal and can act on it.
/// `None` when none is.
pub(super) fn bypass_denial<R: Copy>(
    findings: &[Finding<R>],
    denies: fn(R) -> bool,
) -> Option<String> {
    let reasons: Vec<String> = findings
        .iter()
        .filter(|finding| denies(finding.rule))
        .map(|finding| {
            let mut words = match &finding.target {
                Some(target) => format!("{} ({target})", finding.reason),
                None => finding.reason.clone(),
            };
            if let Some(instead) = &finding.instead {
                words.push_str("; instead, ");
                words.push_str(instead);
            }
            words
        })
        .collect();
    (!reasons.is_empty()).then(|| reasons.join("; "))
}
