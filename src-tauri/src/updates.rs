use std::{process::Command, time::Duration};
use tauri::{http::header::HeaderValue, AppHandle};
use tauri_plugin_updater::{Result, UpdaterExt};

pub fn start(app: &AppHandle) {
    let Some(repository) = app
        .config()
        .plugins
        .0
        .get("airmeshUpdates")
        .and_then(|config| config.get("repository"))
        .and_then(|value| value.as_str())
        .map(str::to_owned)
    else {
        return;
    };

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(5)).await;
        loop {
            let repository = repository.clone();
            if let Ok(Some((asset_base, manifest_id, token))) =
                tauri::async_runtime::spawn_blocking(move || release_access(&repository)).await
            {
                if let Err(error) = apply_update(&app, &asset_base, manifest_id, &token).await {
                    eprintln!("AirMesh update failed: {error}");
                }
            }
            tokio::time::sleep(Duration::from_secs(30 * 60)).await;
        }
    });
}

fn github(args: &[&str]) -> Option<String> {
    let mut cli = Command::new("gh");
    cli.args(args).env("GH_PROMPT_DISABLED", "1");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cli.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let output = cli.output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn release_access(repository: &str) -> Option<(String, u64, String)> {
    let latest = format!("repos/{repository}/releases/latest");
    let manifest_id = github(&[
        "api",
        "--hostname",
        "github.com",
        &latest,
        "--jq",
        ".assets[] | select(.name == \"latest.json\") | .id",
    ])?
    .parse()
    .ok()?;
    let token = github(&["auth", "token", "--hostname", "github.com"])?;
    let base = format!("https://api.github.com/repos/{repository}/releases/assets/");
    Some((base, manifest_id, token))
}

async fn apply_update(app: &AppHandle, base: &str, manifest_id: u64, token: &str) -> Result<()> {
    let mut auth = HeaderValue::from_str(&format!("Bearer {token}"))?;
    auth.set_sensitive(true);
    let updater = app
        .updater_builder()
        .timeout(Duration::from_secs(120))
        .endpoints(vec![format!("{base}{manifest_id}").parse()?])?
        .header("Authorization", auth)?
        .header("Accept", "application/octet-stream")?
        .build()?;

    if let Some(update) = updater.check().await? {
        // Limit use of the GitHub credential to an asset API URL in this repo.
        let trusted_asset = update
            .download_url
            .as_str()
            .strip_prefix(base)
            .is_some_and(|asset_id| asset_id.parse::<u64>().is_ok());
        if !trusted_asset {
            return Err(tauri_plugin_updater::Error::Network(
                "Release manifest points outside the configured GitHub repository".into(),
            ));
        }
        update.download_and_install(|_, _| {}, || {}).await?;
        app.restart();
    }
    Ok(())
}
