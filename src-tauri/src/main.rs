// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // macOS dev runs the bare binary (no .app bundle), so TCC can only see the
    // Info.plist embedded in the binary itself. Without it, WKWebView
    // getUserMedia mic/camera requests are denied without ever prompting.
    // Bundled .app builds read the bundle's Info.plist and ignore this section.
    #[cfg(target_os = "macos")]
    tauri::embed_plist::embed_info_plist!("../Info.plist");

    kawai_lib::run()
}
