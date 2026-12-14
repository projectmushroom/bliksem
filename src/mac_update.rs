//! Download off the main thread. Exchange the two verified directories only at restart.
use serde_json::Value;
use std::ffi::CString;
use std::io::{self, Error};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const API: &str = "https://api.github.com/repos/projectmushroom/bliksem/releases";

fn release(path: &str) -> Option<Value> {
    let json = crate::di::text(&format!("{API}/{path}")).ok()?;
    serde_json::from_str(&json).ok()
}

pub fn latest() -> Option<String> {
    release("latest")?["tag_name"].as_str()?.strip_prefix('v').map(String::from)
}

fn digest<'a>(release: &'a Value, version: &str) -> Option<&'a str> {
    if release["tag_name"] != format!("v{version}") || release["draft"] != false || release["prerelease"] != false {
        return None;
    }
    let name = format!("BLIKSEM-{version}.dmg");
    let asset = release["assets"].as_array()?.iter().find(|a| a["name"] == name)?;
    let hash = asset["digest"].as_str()?.strip_prefix("sha256:")?;
    (hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hash)
}

pub struct Prepared {
    installed: PathBuf,
    staging: PathBuf,
    swapped: bool,
}

impl Prepared {
    pub fn prepare(version: &str) -> io::Result<Self> {
        if !crate::update::newer(version, crate::update::VERSION) {
            return Err(Error::other("invalid version"));
        }
        let exe = std::env::current_exe()?;
        let installed = exe
            .ancestors()
            .nth(3)
            .filter(|p| p.extension().is_some_and(|ext| ext == "app") && p.join("Contents/MacOS/Bliksem") == exe)
            .ok_or_else(|| Error::other("run from an installed app bundle"))?
            .to_owned();
        let data = release(&format!("tags/v{version}")).ok_or_else(|| Error::other("release unavailable"))?;
        let hash = digest(&data, version).ok_or_else(|| Error::other("missing release digest"))?;
        let template = installed.parent().unwrap().join(".BLIKSEM-backup.XXXXXXXX");
        let output = Command::new("/usr/bin/mktemp").arg("-d").arg(template).output()?;
        if !output.status.success() {
            return Err(Error::other("app folder is not writable"));
        }
        let path = output.stdout.strip_suffix(b"\n").ok_or_else(|| Error::other("invalid staging path"))?;
        let staging = Path::new(std::ffi::OsStr::from_bytes(path)).to_owned();
        let ready = Self { installed, staging, swapped: false };
        let status = Command::new("/bin/bash")
            .args(["-c", include_str!("../packaging/mac/stage-update.sh"), "stage-update"])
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
    fn only_a_matching_stable_release_with_a_sha256_is_eligible() {
        let mut data = serde_json::json!({"tag_name":"v1.2.3","draft":false,"prerelease":false,
            "assets":[{"name":"BLIKSEM-1.2.3.dmg","digest": format!("sha256:{}", "a".repeat(64))}]});
        assert!(digest(&data, "1.2.3").is_some());
        assert!(digest(&data, "1.2.4").is_none());
        data["assets"][0]["digest"] = "sha256:bad".into();
        assert!(digest(&data, "1.2.3").is_none());
    }

    #[test]
    fn exchange_and_rollback_preserve_the_old_bundle() {
        let base = std::env::temp_dir().join(format!("bliksem-swap-{}", std::process::id()));
        std::fs::create_dir(&base).unwrap();
        let mut update = Prepared { installed: base.join("installed.app"), staging: base.join("stage"), swapped: false };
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
