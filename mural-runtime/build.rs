//! Compiles the WebKit web extension (`webext/mural_webext.c`) into a shared
//! library placed in its own directory under `OUT_DIR`, and exports that
//! directory to the crate as `MURAL_WEBEXT_DIR`. The runtime points WebKit's
//! `web-extensions-directory` at it so the extension loads into the web process.
//!
//! WebKit loads every shared object in the directory, so the extension gets its
//! own dir containing nothing else.

use std::path::Path;
use std::process::Command;

fn main() {
    let src = "webext/mural_webext.c";
    println!("cargo:rerun-if-changed={src}");
    println!("cargo:rerun-if-changed=build.rs");

    let out_dir = std::env::var("OUT_DIR").expect("OUT_DIR");
    let webext_dir = Path::new(&out_dir).join("webext");
    std::fs::create_dir_all(&webext_dir).expect("create webext dir");
    let so_path = webext_dir.join("libmuralwebext.so");

    let pkg = "webkit2gtk-web-extension-4.1";
    let cflags = pkg_config_output(&["--cflags", pkg]);
    let libs = pkg_config_output(&["--libs", pkg]);

    let cc = std::env::var("CC").unwrap_or_else(|_| "cc".to_string());
    let mut cmd = Command::new(&cc);
    cmd.args(["-shared", "-fPIC", "-O2", "-o"])
        .arg(&so_path)
        .arg(src);
    for f in cflags.split_whitespace() {
        cmd.arg(f);
    }
    for f in libs.split_whitespace() {
        cmd.arg(f);
    }

    let status = cmd.status().expect("failed to spawn C compiler for web extension");
    assert!(
        status.success(),
        "web extension compilation failed (cc exited with {status})"
    );

    println!(
        "cargo:rustc-env=MURAL_WEBEXT_DIR={}",
        webext_dir.display()
    );
}

fn pkg_config_output(args: &[&str]) -> String {
    let out = Command::new("pkg-config")
        .args(args)
        .output()
        .expect("pkg-config not found");
    assert!(
        out.status.success(),
        "pkg-config {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("pkg-config output not UTF-8")
}
