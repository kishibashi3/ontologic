//! ontologic のライブラリ。

pub mod backend;
mod issue_workflow;
pub mod model;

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
