// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // macOS dev runs the bare binary (no .app bundle), so TCC can only see the
    // Info.plist embedded in the binary itself. Without it, WKWebView
    // getUserMedia mic/camera requests are denied without ever prompting.
    // Bundled .app builds read the bundle's Info.plist and ignore this section.
    #[cfg(target_os = "macos")]
    tauri::embed_plist::embed_info_plist!("../Info.plist");

    // Computer-use helper child processes re-exec THIS binary with protocol
    // env markers: the macOS permission prompt helper, the permission guide
    // (and its probe), and the clipboard helper. Dispatch them before the
    // Tauri shell boots so a helper invocation answers the parent and exits
    // instead of opening a second app window.
    #[cfg(all(target_os = "macos", feature = "computer"))]
    if let Some(code) = run_agent_desktop_helper() {
        std::process::exit(code);
    }

    kawai_lib::run()
}

/// Handles the agent-desktop helper invocations that reach this executable
/// through its own env markers. Returns `None` for a normal app launch.
#[cfg(all(target_os = "macos", feature = "computer"))]
fn run_agent_desktop_helper() -> Option<i32> {
    use std::io::{BufWriter, Write};

    if let Some((exit_code, response)) = agent_desktop_macos::permission_prompt_helper_from_env() {
        let stdout = std::io::stdout();
        let mut writer = BufWriter::new(stdout.lock());
        let wrote = writer
            .write_all(response.as_bytes())
            .and_then(|()| writer.write_all(b"\n"))
            .and_then(|()| writer.flush());
        return Some(if wrote.is_ok() { i32::from(exit_code) } else { 1 });
    }
    if let Some(exit_code) = agent_desktop_macos::permission_guide_from_env() {
        return Some(i32::from(exit_code));
    }
    if std::env::var("AGENT_DESKTOP_MACOS_HELPER_MODE").is_ok() {
        return Some(agent_desktop_macos::clipboard_helper_from_env());
    }
    None
}
