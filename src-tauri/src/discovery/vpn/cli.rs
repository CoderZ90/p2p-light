use std::{path::Path, process::Stdio, time::Duration};
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

pub(super) async fn read(path: &Path, args: &[&str], limit: u64) -> Option<Vec<u8>> {
    timeout(Duration::from_secs(3), async {
        let mut command = Command::new(path);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        let mut child = command.spawn().ok()?;
        let output = child.stdout.take()?;
        let mut bytes = Vec::new();
        output.take(limit + 1).read_to_end(&mut bytes).await.ok()?;
        if bytes.len() as u64 > limit || !child.wait().await.ok()?.success() {
            return None;
        }
        Some(bytes)
    })
    .await
    .ok()
    .flatten()
}
