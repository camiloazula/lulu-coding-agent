//! Installing with nobody to ask: what a test does with a plugin it wants in
//! place, agreeing to whatever its plan says.

use capability_plugins::install::{self, AddReport, InstallError, PrepareRequest};

/// Fetch what `request` names and install it.
pub(crate) async fn install(request: PrepareRequest<'_>) -> Result<AddReport, InstallError> {
    let prepared = install::prepare(request).await?;
    let consent = prepared.plan().agreed_by_answer();
    prepared.apply(consent, &[]).await
}
