//! Lyrion Tauri host (M0 skeleton).
//!
//! Only the minimal window/plugin shell is initialized here. No commands,
//! database, audio stream, network client, or scanning logic are implemented
//! in M0. Startup stays offline and does not open audio devices.

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|_app, _args, _cwd| {}))
        .plugin(tauri_plugin_dialog::init())
        .run(tauri::generate_context!())
        .expect("error while running Lyrion");
}
