//! What kasumi says it is: the User-Agent string and the User-Agent Client
//! Hints (https://wicg.github.io/ua-client-hints/).
//!
//! The string is the reduced one Chromium sends on the platform, with the
//! version of the Chromium the goldens are taken from, and `kasumi/<version>`
//! at the end. Sites pick what they serve by this string, and the page
//! kasumi is compared on is the one Chromium gets. As in Chromium, it holds
//! no device model and no detailed version of the operating system.

/// The major version of the Chromium the goldens are taken from.
pub(crate) const CHROMIUM_MAJOR: &str = "159";

/// The version of kasumi.
pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

/// `Sec-CH-UA-Platform`, and `navigator.userAgentData.platform`.
pub(crate) const PLATFORM: &str = if cfg!(target_os = "android") {
    "Android"
} else if cfg!(target_os = "ios") {
    "iOS"
} else if cfg!(target_os = "macos") {
    "macOS"
} else if cfg!(target_os = "windows") {
    "Windows"
} else {
    "Linux"
};

/// `Sec-CH-UA-Mobile`.
pub(crate) const MOBILE: bool = cfg!(any(target_os = "android", target_os = "ios"));

/// `navigator.platform`, as Chromium has it.
pub(crate) const NAVIGATOR_PLATFORM: &str = if cfg!(target_os = "android") {
    "Linux armv81"
} else if cfg!(target_os = "ios") {
    "iPhone"
} else if cfg!(target_os = "macos") {
    "MacIntel"
} else if cfg!(target_os = "windows") {
    "Win32"
} else {
    "Linux x86_64"
};

/// The `architecture` hint.
pub(crate) const ARCHITECTURE: &str =
    if cfg!(any(target_arch = "aarch64", target_arch = "arm")) { "arm" } else { "x86" };

/// The `bitness` hint.
pub(crate) const BITNESS: &str = if cfg!(target_pointer_width = "32") { "32" } else { "64" };

/// The User-Agent string.
pub fn user_agent() -> String {
    // The part in parentheses is frozen by the User-Agent reduction.
    let (system, mobile) = if cfg!(target_os = "android") {
        ("Linux; Android 10; K", " Mobile")
    } else if cfg!(target_os = "ios") {
        ("iPhone; CPU iPhone OS 18_0 like Mac OS X", " Mobile")
    } else if cfg!(target_os = "macos") {
        ("Macintosh; Intel Mac OS X 10_15_7", "")
    } else if cfg!(target_os = "windows") {
        ("Windows NT 10.0; Win64; x64", "")
    } else {
        ("X11; Linux x86_64", "")
    };
    format!(
        "Mozilla/5.0 ({system}) AppleWebKit/537.36 (KHTML, like Gecko) \
         Chrome/{CHROMIUM_MAJOR}.0.0.0{mobile} Safari/537.36 kasumi/{VERSION}"
    )
}

/// The brands, with their major versions: the engine kasumi is measured
/// against, kasumi itself, and a brand that does not exist, which clients
/// must tolerate (UA Client Hints §3.1.1).
pub(crate) fn brands() -> [(&'static str, &'static str); 3] {
    let major = VERSION.split('.').next().unwrap_or("0");
    [("Chromium", CHROMIUM_MAJOR), ("kasumi", major), ("Not/A)Brand", "8")]
}

/// The value of `Sec-CH-UA`.
pub(crate) fn sec_ch_ua() -> String {
    let brands: Vec<String> =
        brands().iter().map(|(brand, version)| format!("\"{brand}\";v=\"{version}\"")).collect();
    brands.join(", ")
}
