//! Writes of the managed compose file.

use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;

/// Mode of a compose file that does not exist yet: it may hold inline
/// secrets, so it is not world-readable.
const NEW_FILE_MODE: u32 = 0o640;

/// Write `content` to `tmp`, with the permission bits of `target` if it
/// exists (else `0640`), so the rename that follows keeps the mode of the
/// file it replaces.
pub fn write_tmp_like(tmp: &Path, content: &[u8], target: &Path) -> std::io::Result<()> {
    let mode = std::fs::metadata(target)
        .map(|m| m.permissions().mode() & 0o7777)
        .unwrap_or(NEW_FILE_MODE);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(mode)
        .open(tmp)?;
    // A leftover tmp file keeps its old mode on open: set it explicitly.
    file.set_permissions(std::fs::Permissions::from_mode(mode))?;
    file.write_all(content)?;
    file.sync_all()
}

/// Largest extra config file sent along with the compose file.
pub const MAX_EXTRA_FILE_BYTES: u64 = 1024 * 1024;

/// Read an extra config file as text; larger than [`MAX_EXTRA_FILE_BYTES`]
/// is an error, so one big file cannot fill the node's memory or the response.
pub fn read_extra_file(path: &Path) -> std::io::Result<String> {
    let len = std::fs::metadata(path)?.len();
    if len > MAX_EXTRA_FILE_BYTES {
        return Err(std::io::Error::other(format!(
            "{len} bytes, larger than the limit of {MAX_EXTRA_FILE_BYTES}"
        )));
    }
    std::fs::read_to_string(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
    }

    #[test]
    fn keeps_mode_of_existing_target() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("docker-compose.yaml");
        let tmp = dir.path().join("docker-compose.yaml.tmp");
        std::fs::write(&target, "old").unwrap();
        std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
        // A leftover tmp file with a wide mode must not keep it.
        std::fs::write(&tmp, "stale").unwrap();
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o666)).unwrap();

        write_tmp_like(&tmp, b"new", &target).unwrap();

        assert_eq!(mode(&tmp), 0o600);
        assert_eq!(std::fs::read_to_string(&tmp).unwrap(), "new");
    }

    #[test]
    fn extra_file_over_limit_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let small = dir.path().join("small.env");
        let big = dir.path().join("big.env");
        std::fs::write(&small, "A=1").unwrap();
        std::fs::File::create(&big)
            .unwrap()
            .set_len(MAX_EXTRA_FILE_BYTES + 1)
            .unwrap();

        assert_eq!(read_extra_file(&small).unwrap(), "A=1");
        assert!(read_extra_file(&big).is_err());
    }

    #[test]
    fn new_file_is_not_world_readable() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("docker-compose.yaml");
        let tmp = dir.path().join("docker-compose.yaml.tmp");

        write_tmp_like(&tmp, b"new", &target).unwrap();

        assert_eq!(mode(&tmp) & 0o007, 0);
    }
}
