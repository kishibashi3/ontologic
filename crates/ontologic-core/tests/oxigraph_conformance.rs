//! Oxigraph アダプタを適合試験（`ontologic_core::conformance`）に通す。

use ontologic_core::OxigraphBackend;
use ontologic_core::conformance::conformance;

#[test]
fn oxigraph_in_memory_passes_conformance() {
    conformance(|| OxigraphBackend::in_memory().expect("メモリ内ストア"));
}
