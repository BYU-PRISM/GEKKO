//! The crate holds sources, tests and documents only: no executable and
//! no source code of the APMonitor or CPOPT engines. The `apm` executable
//! is delivered separately.

use std::path::{Path, PathBuf};

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            // build output is not part of the crate
            if path.file_name().is_some_and(|name| name == "target") {
                continue;
            }
            files(&path, out);
        } else {
            out.push(path);
        }
    }
}

#[test]
fn no_executable_and_no_engine_source_is_in_the_crate() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut all = Vec::new();
    files(root, &mut all);
    assert!(all.len() > 20, "the crate's files were not found");

    // compiled code, and the languages the engines are written in
    let forbidden = [
        "exe", "dll", "so", "dylib", "a", "lib", "o", "obj", "pdb", "rlib", "wasm", "bin", "f", "f77", "f90", "f95",
        "for", "c", "cc", "cpp", "h", "hpp", "mod",
    ];
    let allowed_mod = ["mod.rs"];
    let mut found = Vec::new();
    for path in &all {
        let name = path.file_name().unwrap().to_string_lossy().to_lowercase();
        let extension = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        // AMPL model files written by tests of the AMPL extension are text fixtures
        let is_text_fixture = extension == "mod" && path.components().any(|c| c.as_os_str() == "fixtures");
        if forbidden.contains(&extension.as_str()) && !allowed_mod.contains(&name.as_str()) && !is_text_fixture {
            found.push(path.clone());
        }
        // the engines' own file names
        let stem = name.split('.').next().unwrap_or("");
        if ["apm", "apmonitor", "cpopt", "apopt", "bpopt", "ipopt"].contains(&stem)
            && ["rs", "toml"].contains(&extension.as_str())
        {
            found.push(path.clone());
        }
    }
    assert!(found.is_empty(), "files that must not be in the crate: {found:?}");

    // the package list in Cargo.toml names sources and documents only
    let manifest = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let include = manifest.lines().find(|line| line.starts_with("include")).expect("Cargo.toml has an include list");
    for part in ["bin", "target", ".exe"] {
        assert!(!include.contains(part), "the include list must not name {part}");
    }
    assert!(!manifest.contains("build ="), "no build script");
    assert!(!root.join("build.rs").exists(), "no build script");
}
