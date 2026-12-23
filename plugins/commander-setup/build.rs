//! Embeds the programs from COMMANDER_FILES (a folder, set by scripts\build-commander-setup.ps1). Without it (clippy, tests,
//! a workspace build) they are empty, and the setup says so instead of installing.
use std::{env, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.ico");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-env-changed=COMMANDER_FILES");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let from = env::var_os("COMMANDER_FILES").map(PathBuf::from);
    for (src, name) in [("rust-explorer.exe", "rust-commander.exe"), ("winrust-notes.exe", "winrust-notes.exe")] {
        let bytes = match &from {
            Some(d) => { println!("cargo:rerun-if-changed={}", d.join(src).display()); fs::read(d.join(src)).unwrap() }
            None => vec![],
        };
        fs::write(out.join(name), bytes).unwrap();
    }
    embed_resource::compile("app.rc", embed_resource::NONE).manifest_required().unwrap();
}
