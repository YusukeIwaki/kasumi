//! Links the TLS implementation the operating system provides.
//!
//! - Linux: the system OpenSSL, found through `pkg-config`.
//! - Elsewhere: nothing yet.

use std::env;
use std::process::Command;

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
        return;
    }
    let Ok(output) = Command::new("pkg-config").args(["--libs", "openssl"]).output() else {
        panic!("kasumi-tls: pkg-config is not installed");
    };
    if !output.status.success() {
        panic!("kasumi-tls: OpenSSL not found. On Debian/Ubuntu: apt install libssl-dev");
    }
    for flag in String::from_utf8_lossy(&output.stdout).split_whitespace() {
        if let Some(dir) = flag.strip_prefix("-L") {
            println!("cargo:rustc-link-search=native={dir}");
        } else if let Some(lib) = flag.strip_prefix("-l") {
            println!("cargo:rustc-link-lib={lib}");
        }
    }
}
