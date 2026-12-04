//! Builds the small C++ shim that talks to obs-browser's panel interface.

fn main() {
    println!("cargo:rerun-if-changed=shim/qcef_shim.cpp");
    let mut shim = cc::Build::new();
    shim.cpp(true).std("c++17").file("shim/qcef_shim.cpp").warnings(true);
    let target_env = std::env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    if target_env == "msvc" {
        // Match the std::string layout of OBS's release builds, whatever the cargo profile.
        shim.define("_ITERATOR_DEBUG_LEVEL", "0");
    }
    shim.compile("sc_qcef_shim");

    // libobs and the frontend API are resolved when OBS loads the plugin; macOS's linker must
    // be told to allow that.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        println!("cargo:rustc-cdylib-link-arg=-undefined");
        println!("cargo:rustc-cdylib-link-arg=dynamic_lookup");
    }
}
