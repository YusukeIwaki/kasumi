//! Links JavaScriptCore.
//!
//! - macOS / iOS: the system `JavaScriptCore.framework`.
//! - Linux: `javascriptcoregtk` found through `pkg-config`.
//! - Other targets (Android, Windows): set `KASUMI_JSC_LIB_DIR` to a directory
//!   containing a JavaScriptCore build, and optionally `KASUMI_JSC_LIB_NAME`.

use std::env;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=KASUMI_JSC_LIB_DIR");
    println!("cargo:rerun-if-env-changed=KASUMI_JSC_LIB_NAME");

    if let Ok(dir) = env::var("KASUMI_JSC_LIB_DIR") {
        let name = env::var("KASUMI_JSC_LIB_NAME").unwrap_or_else(|_| "JavaScriptCore".into());
        println!("cargo:rustc-link-search=native={dir}");
        println!("cargo:rustc-link-lib={name}");
        return;
    }

    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    match target_os.as_str() {
        "macos" | "ios" => println!("cargo:rustc-link-lib=framework=JavaScriptCore"),
        "linux" => link_with_pkg_config(),
        other => panic!(
            "kasumi-js: no default JavaScriptCore for target_os={other}; set KASUMI_JSC_LIB_DIR"
        ),
    }
}

fn link_with_pkg_config() {
    for package in ["javascriptcoregtk-4.1", "javascriptcoregtk-4.0"] {
        let Ok(output) = Command::new("pkg-config")
            .args(["--libs", package])
            .output()
        else {
            panic!("kasumi-js: pkg-config is not installed");
        };
        if !output.status.success() {
            continue;
        }
        for flag in String::from_utf8_lossy(&output.stdout).split_whitespace() {
            if let Some(dir) = flag.strip_prefix("-L") {
                println!("cargo:rustc-link-search=native={dir}");
            } else if let Some(lib) = flag.strip_prefix("-l") {
                println!("cargo:rustc-link-lib={lib}");
            }
        }
        return;
    }
    panic!(
        "kasumi-js: JavaScriptCore not found. On Debian/Ubuntu: apt install libjavascriptcoregtk-4.1-dev"
    );
}
