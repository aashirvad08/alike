//! Small JSON files only the user can read, replaced atomically.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;

/// Largest store file read. Anything bigger is not ours.
pub(crate) const MAX_FILE_BYTES: u64 = 4 << 20;

/// A store's file. One that could not be read (too many open files, a disk that
/// is not there) is never written over: what it holds is not known.
#[derive(Debug, Clone)]
pub(crate) struct Source {
    pub(crate) path: PathBuf,
    /// Why it could not be read.
    pub(crate) unreadable: Option<String>,
}

/// Writes `bytes` to a store's file through a temporary file and a rename, mode
/// 0600, in a directory made 0700 if needed.
pub(crate) fn write_private(source: &Source, bytes: &[u8]) -> std::io::Result<()> {
    let file = &source.path;
    if let Some(reason) = &source.unreadable {
        return Err(std::io::Error::other(format!(
            "it could not be read ({reason}), so it is not written over"
        )));
    }
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    // Another alike may be writing it too.
    let temp = file.with_extension(format!("json.tmp-{}", std::process::id()));
    let written = (|| {
        let mut out = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&temp)?;
        out.write_all(bytes)?;
        out.sync_all()?;
        fs::rename(&temp, file)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temp);
    }
    written
}

/// Reads a store file: `None` if it does not exist. One that is too large, or does
/// not parse, is moved aside to `<name>.corrupt`; one that cannot be read now
/// stays where it is, and is not written over. The returned warning says which.
pub(crate) fn read_json<T: serde::de::DeserializeOwned>(
    file: PathBuf,
) -> (Option<T>, Source, Option<String>) {
    let source = |unreadable| Source {
        path: file.clone(),
        unreadable,
    };
    let read = fs::metadata(&file).and_then(|m| {
        if m.len() > MAX_FILE_BYTES {
            return Ok(Err(format!("{} bytes is too large", m.len())));
        }
        fs::read(&file).map(Ok)
    });
    let parsed = match read {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (None, source(None), None),
        Err(e) => {
            let warning = format!(
                "{} could not be read ({e}); it is left as it is",
                file.display()
            );
            return (None, source(Some(e.to_string())), Some(warning));
        }
        Ok(bytes) => {
            bytes.and_then(|bytes| serde_json::from_slice::<T>(&bytes).map_err(|e| e.to_string()))
        }
    };
    match parsed {
        Ok(value) => (Some(value), source(None), None),
        Err(reason) => {
            let aside = file.with_extension("json.corrupt");
            let _ = fs::rename(&file, &aside);
            let warning = format!(
                "{} was damaged ({reason}); starting empty. The old file is at {}",
                file.display(),
                aside.display()
            );
            (None, source(None), Some(warning))
        }
    }
}
