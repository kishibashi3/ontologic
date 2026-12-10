//! ontologic のライブラリ。

mod backend;
pub mod conformance;
mod error;
mod issue_workflow;
mod model;
mod oxigraph_backend;
mod store;
mod types;
mod wire;

pub use backend::*;
pub use error::{BackendError, Error};
pub use model::*;
pub use oxigraph_backend::OxigraphBackend;
pub use store::{ConflictPolicy, PolicyOutcome, Store};
pub use types::*;

pub use issue_workflow::run_issue_workflow;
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
