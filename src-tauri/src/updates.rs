use std::time::Duration;
use tauri::AppHandle;
use tauri_plugin_updater::UpdaterExt;

pub fn start(app: &AppHandle) {
    // Development builds and portable builds without a release feed stay offline.
    let Ok(updater) = app
        .updater_builder()
        .timeout(Duration::from_secs(15))
        .build()
    else {
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(5)).await;
        loop {
            match updater.check().await {
                Ok(Some(update)) => match update.download_and_install(|_, _| {}, || {}).await {
                    Ok(()) => app.restart(),
                    Err(error) => eprintln!("AirMesh update failed: {error}"),
                },
                Ok(None) => {}
                Err(error) => eprintln!("AirMesh update check failed: {error}"),
            }
            tokio::time::sleep(Duration::from_secs(30 * 60)).await;
        }
    });
}
