use std::{
    io::{self, Write},
    path::{Path, PathBuf},
};

pub(super) fn load(config: &Path) -> io::Result<Option<PathBuf>> {
    match std::fs::read(config) {
        Ok(content) => serde_json::from_slice(&content).map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub(super) fn save(config: &Path, folder: &Path) -> io::Result<()> {
    let parent = config.parent().ok_or(io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(parent)?;
    let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer(&mut temporary, folder)?;
    temporary.flush()?;
    temporary.as_file().sync_all()?;
    temporary.persist(config)?;
    Ok(())
}

pub(super) fn clear(config: &Path) -> io::Result<()> {
    match std::fs::remove_file(config) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}
