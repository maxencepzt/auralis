fn main() {
    // Windows: embed the icon in auralis.exe (Explorer, taskbar before the window opens).
    // MSVC gives the main thread 1 MB of stack (8 MB on macOS/Linux); the UI copies
    // ~70 KB snapshots around and debug builds keep several copies on the stack.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bins=/STACK:8388608");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=assets/icon.rc");
        println!("cargo:rerun-if-changed=assets/icon.ico");
        embed_resource::compile("assets/icon.rc", embed_resource::NONE)
            .manifest_optional()
            .expect("compile the icon resource");
    }
}
