//! Embeds the installer's icon, version information and manifest.

#[allow(dead_code)]
mod logo {
    include!("src/logo.rs");
}

fn main() {
    println!("cargo:rerun-if-changed=src/logo.rs");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let icon = out.join("setup.ico");
    std::fs::write(&icon, logo::ico()).expect("write the icon");
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon(icon.to_str().expect("the icon's path is unicode"));
    resource.set("ProductName", "Stream Chat");
    resource.set("FileDescription", "Stream Chat for OBS Studio: setup");
    resource.set("CompanyName", "OXOPOHA");
    resource.set("LegalCopyright", "OXOPOHA, GNU GPL v3");
    resource.set("OriginalFilename", "stream-chat-setup.exe");
    resource.set_manifest(MANIFEST);
    if let Err(error) = resource.compile() {
        println!("cargo:warning=the icon and the version information were not embedded: {error}");
    }

    // People start the installer from the downloads folder, where any other download may lie
    // beside it. Libraries are therefore looked for in System32 only (0x800 is
    // LOAD_LIBRARY_SEARCH_SYSTEM32); `main` says the same for those loaded later.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    }
}

/// `asInvoker`: the window needs no rights. The step that writes into a protected folder asks for
/// them in a process of its own.
const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="OXOPOHA.StreamChat.Setup" version="1.0.0.0"/>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
    </windowsSettings>
  </application>
  <dependency><dependentAssembly>
    <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly></dependency>
</assembly>"#;
