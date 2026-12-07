use std::{
    io,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

const MAX_SUFFIX: u32 = 1000;

pub(super) fn duplicate_candidate(path: &Path, size: u64) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() == size)
}

pub(super) async fn matches(path: &Path, size: u64, expected: [u8; 32]) -> bool {
    let Ok(before) = tokio::fs::symlink_metadata(path).await else {
        return false;
    };
    if !before.is_file() || before.len() != size {
        return false;
    }
    let Ok(mut existing) = open_regular(path).await else {
        return false;
    };
    let Ok(opened) = existing.metadata().await else {
        return false;
    };
    let stamp = before.modified().ok();
    if !opened.is_file() || opened.len() != size || stamp.is_none() || opened.modified().ok() != stamp {
        return false;
    }
    if super::digest::file(&mut existing, size).await.ok() != Some(expected) {
        return false;
    }
    let Ok(current) = open_regular(path).await else {
        return false;
    };
    let Ok(after) = current.metadata().await else {
        return false;
    };
    if !after.is_file() || after.len() != size || after.modified().ok() != stamp {
        return false;
    }
    match (
        same_file::Handle::from_file(existing.into_std().await),
        same_file::Handle::from_file(current.into_std().await),
    ) {
        (Ok(original), Ok(current)) => original == current,
        _ => false,
    }
}

async fn open_regular(path: &Path) -> io::Result<tokio::fs::File> {
    let mut options = tokio::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    #[cfg(windows)]
    options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    options.open(path).await
}

pub(super) fn publish(
    mut staged: NamedTempFile,
    destination: &Path,
    keep_both: bool,
) -> io::Result<PathBuf> {
    let mut candidate = destination.to_owned();
    for suffix in 0..=MAX_SUFFIX {
        match staged.persist_noclobber(&candidate) {
            Ok(_) => return Ok(candidate),
            Err(error)
                if keep_both
                    && suffix < MAX_SUFFIX
                    && (error.error.kind() == io::ErrorKind::AlreadyExists
                        || candidate.is_dir()) =>
            {
                staged = error.file;
                candidate = numbered(destination, suffix + 1)?;
            }
            Err(error) => return Err(error.error),
        }
    }
    unreachable!("the final candidate returns its result")
}

fn numbered(destination: &Path, suffix: u32) -> io::Result<PathBuf> {
    let stem = destination
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or(io::ErrorKind::InvalidInput)?;
    let extension = destination
        .extension()
        .and_then(|extension| extension.to_str());
    let suffix = format!(" ({suffix})");
    // Leave enough space for the suffix on filesystems with a 255-byte name limit.
    let extension = extension.filter(|ext| ext.len() + suffix.len() + 1 < 255);
    let budget = 255 - suffix.len() - extension.map_or(0, |ext| ext.len() + 1);
    let mut end = stem.len().min(budget);
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    let mut name = format!("{}{suffix}", &stem[..end]);
    if let Some(extension) = extension {
        name.push('.');
        name.push_str(extension);
    }
    Ok(destination.with_file_name(name))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};

    #[tokio::test]
    async fn the_same_name_and_size_are_insufficient_to_skip() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("notes.txt");
        fs::write(&path, b"one").unwrap();
        let matching = ring::digest::digest(&ring::digest::SHA256, b"one");
        let different = ring::digest::digest(&ring::digest::SHA256, b"two");
        assert!(duplicate_candidate(&path, 3));
        assert!(matches(&path, 3, matching.as_ref().try_into().unwrap()).await);
        assert!(!matches(&path, 3, different.as_ref().try_into().unwrap()).await);
    }

    #[test]
    fn keep_both_preserves_existing_files_and_skips_taken_suffixes() {
        let directory = tempfile::tempdir().unwrap();
        let original = directory.path().join("notes.txt");
        let first = directory.path().join("notes (1).txt");
        fs::write(&original, b"original").unwrap();
        fs::write(&first, b"previous copy").unwrap();

        let staged = NamedTempFile::new_in(directory.path()).unwrap();
        assert_eq!(
            publish(staged, &original, false).unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );

        let mut staged = NamedTempFile::new_in(directory.path()).unwrap();
        staged.write_all(b"incoming").unwrap();
        let copy = publish(staged, &original, true).unwrap();
        assert_eq!(copy, directory.path().join("notes (2).txt"));
        assert_eq!(fs::read(copy).unwrap(), b"incoming");
        assert_eq!(fs::read(original).unwrap(), b"original");
        assert_eq!(fs::read(first).unwrap(), b"previous copy");
    }

    #[test]
    fn long_unicode_names_keep_their_extension() {
        let name = format!("{}.txt", "é".repeat(125));
        let copy = numbered(Path::new(&name), 12).unwrap();
        let name = copy.to_str().unwrap();
        assert!(name.ends_with(" (12).txt"));
        assert!(name.len() <= 255);
    }
}
