#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod discovery;
mod identity;
mod updates;
use discovery::{
    protocol::{valid_name, Device},
    Shared, Snapshot,
};
use tauri::Manager;

#[tauri::command]
async fn discovery_snapshot(state: tauri::State<'_, Shared>) -> Result<Snapshot, String> {
    Ok(state.lock().await.snapshot())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(Shared::default())
        .setup(|app| {
            let state = app.state::<Shared>().inner().clone();
            let device = app
                .path()
                .app_data_dir()
                .map_err(|e| e.to_string())
                .and_then(|dir| {
                    identity::load(&dir)
                        .map_err(|e| format!("Cannot load identity from {} ({e}).", dir.display()))
                })
                .map(|id| Device {
                    id,
                    name: std::env::var("COMPUTERNAME")
                        .or_else(|_| std::env::var("HOSTNAME"))
                        .or_else(|_| std::fs::read_to_string("/etc/hostname"))
                        .map(|s| s.trim().to_owned())
                        .ok()
                        .filter(|s| valid_name(s))
                        .unwrap_or_else(|| format!("Device-{}", &id.to_string()[..8])),
                    platform: std::env::consts::OS.into(),
                });
            tauri::async_runtime::spawn(discovery::run(state, device));
            updates::start(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![discovery_snapshot])
        .run(tauri::generate_context!())
        .expect("AirMesh desktop runtime failed");
}
