//! Compiles crates/ui to WebAssembly and writes it with its loader to desktop/ui/pkg, where Vite picks it up.

use std::path::Path;
use std::process::Command;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    // A target folder of its own: the cargo that runs this may still hold the lock on the usual one.
    let target = root.join("target/ui");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let built = Command::new(cargo)
        .current_dir(&root)
        .args(["build", "--locked", "--package", "ghrunner-ui", "--profile", "ui", "--target", "wasm32-unknown-unknown", "--target-dir"])
        .arg(&target)
        .status()?;
    if !built.success() {
        return Err("the interface did not compile".into());
    }
    let output = root.join("desktop/ui/pkg");
    wasm_bindgen_cli_support::Bindgen::new()
        .input_path(target.join("wasm32-unknown-unknown/ui/ghrunner-ui.wasm"))
        .web(true)?
        .typescript(false)
        .remove_name_section(true)
        .remove_producers_section(true)
        .generate(output)?;
    Ok(())
}
