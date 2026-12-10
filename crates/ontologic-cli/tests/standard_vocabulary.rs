use oxigraph::io::{RdfFormat, RdfParser};
use oxigraph::model::Quad;
use std::error::Error;
use std::process::Command;

#[test]
fn binary_exports_standard_vocabulary_as_turtle() -> Result<(), Box<dyn Error>> {
    let output = Command::new(env!("CARGO_BIN_EXE_ontologic"))
        .current_dir(std::env::temp_dir())
        .arg("--print-standard-vocabulary")
        .output()?;

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        output.stdout,
        include_bytes!("../../../vocab/ontologic-pm.ttl").as_slice()
    );
    let quads = RdfParser::from_format(RdfFormat::Turtle)
        .for_slice(&output.stdout)
        .collect::<Result<Vec<Quad>, _>>()?;
    assert!(!quads.is_empty());
    Ok(())
}
