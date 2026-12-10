use std::{env, io, path::PathBuf, process::Command};

fn main() -> io::Result<()> {
    for file in [
        "index.html",
        "dashboard.ts",
        "tsconfig.json",
        "package.json",
        "package-lock.json",
        "node_modules/typescript/lib/tsc.js",
    ] {
        println!("cargo:rerun-if-changed=web/{file}");
    }

    let out_dir = env::var_os("OUT_DIR")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("Cargo did not set OUT_DIR"))?;
    let status = Command::new("node")
        .args([
            "web/node_modules/typescript/lib/tsc.js",
            "--project",
            "web/tsconfig.json",
            "--outDir",
        ])
        .arg(out_dir)
        .status()
        .map_err(|error| {
            io::Error::other(format!("Install Node.js to build the dashboard: {error}"))
        })?;
    if !status.success() {
        return Err(io::Error::other(
            "Dashboard compilation failed. Run npm ci --prefix crates/ontologic-cli/web before building.",
        ));
    }
    Ok(())
}
