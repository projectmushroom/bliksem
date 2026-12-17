//! Download off the main thread. Exchange the two verified directories only at restart.
use std::ffi::CString;
use std::io::{self, Error};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Prepared {
    pub executable: PathBuf,
    installed: PathBuf,
    staging: PathBuf,
    swapped: bool,
    _lock: std::fs::File,
}

impl Prepared {
    pub fn prepare(version: &str, hash: &str) -> io::Result<Self> {
        if !crate::update::newer(version, crate::update::VERSION) {
            return Err(Error::other("invalid version"));
        }
        let exe = std::env::current_exe()?;
        let installed = exe
            .ancestors()
            .nth(3)
            .filter(|p| {
                p.extension().is_some_and(|ext| ext == "app")
                    && p.join("Contents/MacOS/Bliksem") == exe
            })
            .ok_or_else(|| Error::other("run from an installed app bundle"))?
            .to_owned();
        let lock = std::fs::File::open(&exe)?;
        lock.try_lock()
            .map_err(|_| Error::other("another update is running"))?;
        let template = installed.parent().unwrap().join(".BLIKSEM-backup.XXXXXXXX");
        let output = Command::new("/usr/bin/mktemp")
            .arg("-d")
            .arg(template)
            .output()?;
        if !output.status.success() {
            return Err(Error::other("app folder is not writable"));
        }
        let path = output
            .stdout
            .strip_suffix(b"\n")
            .ok_or_else(|| Error::other("invalid staging path"))?;
        let staging = Path::new(std::ffi::OsStr::from_bytes(path)).to_owned();
        let ready = Self {
            executable: exe,
            installed,
            staging,
            swapped: false,
            _lock: lock,
        };
        let status = Command::new("/bin/bash")
            .args([
                "-c",
                include_str!("../packaging/mac/stage-update.sh"),
                "stage-update",
            ])
            .arg(&ready.staging)
            .args([version, hash])
            .status()?;
        if !status.success() {
            return Err(Error::other("download or bundle verification failed"));
        }
        Ok(ready)
    }

    /// The same atomic operation restores the old app if exec fails.
    pub fn exchange(&mut self) -> io::Result<()> {
        let old = CString::new(self.installed.as_os_str().as_bytes())?;
        let new = CString::new(self.staging.join("BLIKSEM.app").as_os_str().as_bytes())?;
        // SAFETY: both C strings are NUL-terminated and live through this call.
        if unsafe { libc::renamex_np(old.as_ptr(), new.as_ptr(), libc::RENAME_SWAP) } != 0 {
            return Err(Error::last_os_error());
        }
        self.swapped = !self.swapped;
        Ok(())
    }
}

impl Drop for Prepared {
    fn drop(&mut self) {
        if !self.swapped {
            let _ = std::fs::remove_dir_all(&self.staging);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exchange_and_rollback_preserve_the_old_bundle() {
        let base = std::env::temp_dir().join(format!("bliksem-swap-{}", std::process::id()));
        std::fs::create_dir(&base).unwrap();
        let mut update = Prepared {
            executable: base.join("installed.app/Contents/MacOS/Bliksem"),
            installed: base.join("installed.app"),
            staging: base.join("stage"),
            swapped: false,
            _lock: std::fs::File::open(&base).unwrap(),
        };
        std::fs::create_dir(&update.installed).unwrap();
        std::fs::create_dir_all(update.staging.join("BLIKSEM.app")).unwrap();
        let marker = update.installed.join("old");
        std::fs::write(&marker, "old").unwrap();
        update.exchange().unwrap();
        assert!(!marker.exists());
        update.exchange().unwrap();
        assert!(marker.exists());
        drop(update);
        std::fs::remove_dir_all(base).unwrap();
    }
}
