//! Tests of the runner's builder.

use super::*;

#[test]
fn builder_reports_a_missing_model() {
    let error = Runner::<(), String>::builder()
        .build()
        .err()
        .expect("a model-less agent must not be constructed");

    assert_eq!(error, RunnerBuildError::MissingModel);
}
