//! ontologic のライブラリ。いまは作業場の確認用に版を返すだけで、製品の機能は無い。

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
