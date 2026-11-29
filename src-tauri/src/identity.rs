use std::{
    fs,
    io::{self, Write},
    path::Path,
};
use tempfile::NamedTempFile;
use uuid::Uuid;

pub fn load(dir: &Path) -> io::Result<Uuid> {
    fs::create_dir_all(dir)?;
    let path = dir.join("device-id");
    let read = || -> io::Result<Uuid> {
        let text = fs::read_to_string(&path)?;
        Uuid::parse_str(text.trim()).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
    };
    match read() {
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        result => return result,
    }
    let id = Uuid::new_v4();
    let mut pending = NamedTempFile::new_in(dir)?;
    writeln!(pending, "{id}")?;
    pending.as_file().sync_all()?;
    match pending.persist_noclobber(path.as_path()) {
        Ok(_) => Ok(id),
        Err(err) if err.error.kind() == io::ErrorKind::AlreadyExists => read(),
        Err(err) => Err(err.error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrent_starts_share_identity_and_corruption_is_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let ids: Vec<_> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..6)
                .map(|_| scope.spawn(|| load(dir.path()).unwrap()))
                .collect();
            workers.into_iter().map(|w| w.join().unwrap()).collect()
        });
        assert!(ids.iter().all(|id| *id == ids[0]));
        fs::write(dir.path().join("device-id"), "broken").unwrap();
        assert_eq!(
            load(dir.path()).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}
