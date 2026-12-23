//! Puts `memory.x` where the linker looks for it, and the touch controller's files where the program does.

use std::{env, error::Error, fs, path::Path, path::PathBuf};

/// Not in the repository. A build without them has no touch.
const OPTIONAL: [&str; 3] = ["touch-firmware-a1990.bin", "touch-firmware-a2141.bin", "touch-calibration.bin"];

fn main() -> Result<(), Box<dyn Error>> {
    let out = PathBuf::from(env::var("OUT_DIR")?);
    fs::copy("memory.x", out.join("memory.x"))?;
    for name in OPTIONAL {
        let file = if Path::new(name).exists() { fs::read(name)? } else { Vec::new() };
        fs::write(out.join(name), file)?;
        println!("cargo::rerun-if-changed={name}");
    }
    println!("cargo::rustc-link-search={}", out.display());
    println!("cargo::rerun-if-changed=memory.x");
    println!("cargo::rerun-if-changed=build.rs");
    Ok(())
}
