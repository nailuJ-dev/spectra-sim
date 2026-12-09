use std::env;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=RUSTC");
    println!("cargo:rerun-if-env-changed=SPECTRA_SOURCE_REVISION");
    let compiler = env::var_os("RUSTC")
        .and_then(|path| Command::new(path).arg("--version").output().ok())
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok());
    if let Some(version) = compiler {
        if let Some(line) = version.lines().next() {
            println!("cargo:rustc-env=SPECTRA_BUILD_RUSTC={line}");
        }
    }
    for (key, name) in [
        ("TARGET", "SPECTRA_BUILD_TARGET"),
        ("PROFILE", "SPECTRA_BUILD_PROFILE"),
    ] {
        if let Ok(value) = env::var(key) {
            println!("cargo:rustc-env={name}={value}");
        }
    }
    if let Ok(revision) = env::var("SPECTRA_SOURCE_REVISION") {
        if matches!(revision.len(), 40 | 64)
            && revision
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            println!("cargo:rustc-env=SPECTRA_BUILD_REVISION={revision}");
        } else {
            println!("cargo:warning=Ignoring malformed SPECTRA_SOURCE_REVISION");
        }
    }
}
