use ring::digest::{Context, SHA256};
use std::io;
use tokio::{fs::File, io::AsyncReadExt};

pub(super) async fn file(file: &mut File, size: u64) -> io::Result<[u8; 32]> {
    let mut hash = Context::new(&SHA256);
    let mut buffer = vec![0; 128 * 1024];
    let mut remaining = size;
    while remaining != 0 {
        let limit = remaining.min(buffer.len() as u64) as usize;
        let count = file.read(&mut buffer[..limit]).await?;
        if count == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        hash.update(&buffer[..count]);
        remaining -= count as u64;
    }
    if file.read(&mut buffer[..1]).await? != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(hash
        .finish()
        .as_ref()
        .try_into()
        .expect("SHA-256 has 32 bytes"))
}
