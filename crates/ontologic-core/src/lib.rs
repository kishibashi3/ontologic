//! ontologic のライブラリ。

pub mod backend;
pub mod conformance;
mod error;
pub mod extraction;
mod identity_candidates;
#[cfg(feature = "persistent")]
mod issue_workflow;
pub mod model;
mod oxigraph_backend;
pub mod record_readers;
pub mod records;
mod store;
mod type_check;
mod verify;
mod view;
mod wire;

pub use error::Error;
pub use identity_candidates::{IdentityCandidate, NameOptions, SharedName, name_key};
#[cfg(feature = "persistent")]
pub use issue_workflow::run_issue_workflow;
pub use oxigraph_backend::OxigraphBackend;
pub use store::{ConflictPolicy, PolicyOutcome, Store};
pub use type_check::{Side, TypeIssue, TypeReport, TypeVerdict};
pub use verify::{Contradiction, FUNCTIONAL, SourceReport};
pub use view::{
    IdentityLink, IdentityView, Resolution, SourceSelector, SplitPlan, SplitRecord, SplitRule,
    StoredFact, TypeRowCounts, TypeSplitPlan, TypeSplitRecord, TypeSplitRule,
};

/// このライブラリの版（`Cargo.toml` の `version`）を返す。
#[must_use]
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::version;

    #[test]
    fn version_is_not_empty() {
        assert!(!version().is_empty());
    }
}
