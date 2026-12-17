//! Stage only the native player from the existing GitHub Omarchy archive.
//! Never unpack arbitrary archive paths or overwrite a tracked plugin file.
use crate::update;
use ring::digest::{Context, SHA256};
use rustix::fs::{CWD, RenameFlags, renameat_with};
use std::fs::{self, File};
use std::io::{self, Error, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const LIMIT: u64 = 256 * 1024 * 1024;

fn managed(exe: &Path) -> bool {
    let relative = format!("bin/{}/bliksem", std::env::consts::ARCH);
    exe.ends_with(relative)
        && exe
            .ancestors()
            .nth(3)
            .is_some_and(|p| p.join(".git").exists() && p.join("manifest.json").is_file())
}

fn download(mut input: impl Read, path: &Path, hash: &str) -> io::Result<()> {
    let mut file = File::create_new(path)?;
    let mut digest = Context::new(&SHA256);
    let mut buf = [0; 65536];
    let mut total = 0;
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > LIMIT {
            return Err(Error::other("archive too large"));
        }
        digest.update(&buf[..n]);
        file.write_all(&buf[..n])?;
    }
    let actual: String = digest
        .finish()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if actual != hash {
        return Err(Error::other("release digest mismatch"));
    }
    Ok(())
}

fn extract(archive: &Path, staged: &Path) -> io::Result<()> {
    let member = format!("./bin/{}/bliksem", std::env::consts::ARCH);
    let status = Command::new("/usr/bin/tar")
        .env_remove("TAR_OPTIONS")
        .env_remove("GZIP")
        .env("PATH", "/usr/bin:/bin")
        .arg("-xOzf")
        .arg(archive)
        .arg("--")
        .arg(member)
        .stdout(File::create_new(staged)?)
        .status()?;
    if !status.success() {
        return Err(Error::other("missing native player"));
    }
    let mut elf = [0; 20];
    let mut file = File::open(staged)?;
    file.read_exact(&mut elf)?;
    let machine = match std::env::consts::ARCH {
        "aarch64" => 183,
        "x86_64" => 62,
        _ => return Err(Error::other("unsupported architecture")),
    };
    if &elf[..6] != b"\x7fELF\x02\x01" || u16::from_le_bytes([elf[18], elf[19]]) != machine {
        return Err(Error::other("wrong player architecture"));
    }
    file.set_permissions(fs::Permissions::from_mode(0o755))?;
    file.sync_all()
}

// Verify that the dynamic loader works and that the version matches the tag.
// A legacy build that ignores --version must never open the real radio.
fn probe(staged: &Path, version: &str) -> io::Result<()> {
    let probe = Command::new(staged)
        .args(["--version", "--demo", "--quit-after", "1"])
        .output()?;
    if !probe.status.success() || probe.stdout != format!("{version}\n").as_bytes() {
        return Err(Error::other("new player failed its version check"));
    }
    Ok(())
}

pub struct Prepared {
    pub executable: PathBuf,
    dir: PathBuf,
    replacing: bool,
    swapped: bool,
    // Serialize the player and any independent system visualizers.
    _lock: File,
}

impl Prepared {
    fn stage(exe: &Path) -> io::Result<Self> {
        // Both versions of a managed install lock the same tracked file.
        let bundled = exe.with_file_name("bliksem");
        let plugin = (exe == bundled || exe.file_name().is_some_and(|s| s == "bliksem.updated"))
            && managed(&bundled);
        let lock = File::open(if plugin { &bundled } else { exe })?;
        lock.try_lock()
            .map_err(|_| Error::other("another update is running"))?;
        let executable = if plugin {
            exe.with_file_name("bliksem.updated")
        } else {
            exe.to_owned()
        };
        let replacing = executable.try_exists()?;
        let template = exe.parent().unwrap().join(".BLIKSEM-backup.XXXXXXXX");
        let output = Command::new("/usr/bin/mktemp")
            .arg("-d")
            .arg(template)
            .output()?;
        if !output.status.success() {
            return Err(Error::other("player folder is not writable"));
        }
        let path = output
            .stdout
            .strip_suffix(b"\n")
            .ok_or_else(|| Error::other("invalid staging path"))?;
        let dir = Path::new(std::ffi::OsStr::from_bytes(path)).to_owned();
        Ok(Self {
            executable,
            dir,
            replacing,
            swapped: false,
            _lock: lock,
        })
    }

    pub fn prepare(version: &str, hash: &str) -> io::Result<Self> {
        let exe = std::env::current_exe()?;
        let ready = Self::stage(&exe)?;
        let running = fs::metadata("/proc/self/exe")?;
        let installed = fs::metadata(&exe)?;
        if (running.dev(), running.ino()) != (installed.dev(), installed.ino()) {
            return Err(Error::other("player already replaced, reopen it"));
        }
        let url = format!(
            "https://github.com/projectmushroom/bliksem/releases/download/v{version}/{}",
            update::asset(version)
        );
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .https_only(true)
            .timeout_global(Some(Duration::from_secs(180)))
            .build()
            .into();
        let response = agent.get(url).call().map_err(Error::other)?;
        let archive = ready.dir.join("release.tar.gz");
        download(response.into_body().into_reader(), &archive, hash)?;
        let staged = ready.dir.join("bliksem");
        extract(&archive, &staged)?;
        fs::remove_file(archive)?;
        probe(&staged, version)?;
        Ok(ready)
    }

    pub fn exchange(&mut self) -> io::Result<()> {
        let staged = self.dir.join("bliksem");
        if self.replacing {
            renameat_with(CWD, &staged, CWD, &self.executable, RenameFlags::EXCHANGE)?;
        } else {
            let (from, to) = if self.swapped {
                (&self.executable, &staged)
            } else {
                (&staged, &self.executable)
            };
            renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE)?;
        }
        self.swapped = !self.swapped;
        Ok(())
    }
}

impl Drop for Prepared {
    fn drop(&mut self) {
        if !self.swapped || !self.replacing {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;

    fn scratch() -> PathBuf {
        let out = Command::new("/usr/bin/mktemp").arg("-d").output().unwrap();
        assert!(out.status.success());
        PathBuf::from(String::from_utf8(out.stdout).unwrap().trim_end())
    }

    #[test]
    fn wrong_digest_and_wrong_arch_cannot_replace_player() {
        let root = scratch();
        let player = root.join("player");
        fs::write(&player, b"original").unwrap();
        let pending = Prepared::stage(&player).unwrap();
        assert!(Prepared::stage(&player).is_err());
        let bad = pending.dir.join("bad");
        assert!(download(&b"broken"[..], &bad, &"a".repeat(64)).is_err());
        let dir = root.join("bin").join(std::env::consts::ARCH);
        fs::create_dir_all(&dir).unwrap();
        let mut elf = [0; 20];
        elf[..6].copy_from_slice(b"\x7fELF\x02\x01");
        elf[18] = if cfg!(target_arch = "aarch64") {
            62
        } else {
            183
        };
        fs::write(dir.join("bliksem"), elf).unwrap();
        let archive = pending.dir.join("wrong.tar.gz");
        assert!(
            Command::new("/usr/bin/tar")
                .arg("-czf")
                .arg(&archive)
                .current_dir(&root)
                .arg("./bin")
                .status()
                .unwrap()
                .success()
        );
        assert!(extract(&archive, &pending.dir.join("bliksem")).is_err());
        let staging = pending.dir.clone();
        drop(pending);
        assert!(!staging.exists());
        assert_eq!(fs::read(&player).unwrap(), b"original");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn atomic_install_and_rollback_preserve_standalone_and_plugin() {
        for managed in [false, true] {
            let root = scratch();
            let exe = root
                .join("bin")
                .join(std::env::consts::ARCH)
                .join("bliksem");
            fs::create_dir_all(exe.parent().unwrap()).unwrap();
            fs::write(&exe, b"old").unwrap();
            if managed {
                fs::create_dir(root.join(".git")).unwrap();
                fs::write(root.join("manifest.json"), b"{}").unwrap();
            }
            let mut pending = Prepared::stage(&exe).unwrap();
            let staged = pending.dir.join("bliksem");
            fs::write(&staged, b"new").unwrap();
            pending.exchange().unwrap();
            assert_eq!(fs::read(&pending.executable).unwrap(), b"new");
            if managed {
                assert_eq!(fs::read(&exe).unwrap(), b"old");
                assert!(Prepared::stage(&pending.executable).is_err());
            }
            // A non-executable replacement fails just as a failed exec would.
            assert!(Command::new(&pending.executable).status().is_err());
            pending.exchange().unwrap();
            assert_eq!(fs::read(&exe).unwrap(), b"old");
            assert!(!exe.with_file_name("bliksem.updated").exists());
            drop(pending);
            fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn verified_native_archive_installs_and_runs() {
        let root = scratch();
        let exe = root.join("player");
        fs::write(&exe, b"old").unwrap();
        let mut pending = Prepared::stage(&exe).unwrap();
        let member = root.join("bin").join(std::env::consts::ARCH);
        fs::create_dir_all(&member).unwrap();
        let fixture = std::env::var_os("BLIKSEM_TEST_BINARY").map(PathBuf::from);
        let binary = fixture.as_deref().unwrap_or(Path::new("/usr/bin/true"));
        fs::copy(binary, member.join("bliksem")).unwrap();
        let archive = Command::new("/usr/bin/tar")
            .current_dir(&root)
            .args(["-czf", "-", "./bin"])
            .output()
            .unwrap();
        assert!(archive.status.success());
        let hash: String = ring::digest::digest(&SHA256, &archive.stdout)
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let file = pending.dir.join("release.tar.gz");
        download(&archive.stdout[..], &file, &hash).unwrap();
        let staged = pending.dir.join("bliksem");
        extract(&file, &staged).unwrap();
        if fixture.is_some() {
            probe(&staged, update::VERSION).unwrap();
        }
        pending.exchange().unwrap();
        assert!(
            Command::new(&exe)
                .arg("--version")
                .stdout(Stdio::null())
                .status()
                .unwrap()
                .success()
        );
        assert_eq!(fs::read(&staged).unwrap(), b"old");
        drop(pending);
        assert!(staged.is_file(), "successful install leaves a backup");
        fs::remove_dir_all(root).unwrap();
    }
}
