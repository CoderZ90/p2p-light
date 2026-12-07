use std::{
    io,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

const MAX_SUFFIX: u32 = 1000;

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
