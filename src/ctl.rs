//! One running player, and a small local socket so the bar and the command line can drive it.
use crate::app::Event;
use std::fs::{File, TryLockError};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::Duration;

pub const COMMANDS: [&str; 14] = ["show", "window", "toggle", "next", "prev", "like", "status", "update", "quit", "sleep", "volume", "rewind", "live", "alerts"];

pub fn valid(word: &str, arg: &str) -> bool {
    let max = match word {
        "volume" => 100,
        "sleep" => 1440,
        "rewind" => 600,
        "alerts" => return matches!(arg, "off" | "tracks" | "artists"),
        _ => return false,
    };
    arg.len() <= 4 && arg.parse::<u32>().is_ok_and(|n| n <= max)
}

fn path() -> PathBuf {
    if std::env::var_os("BLIKSEM_DATA").is_none() {
        if let Some(run) = std::env::var_os("XDG_RUNTIME_DIR") {
            return PathBuf::from(run).join("bliksem.sock");
        }
    }
    crate::app::data_dir().join("bliksem.sock")
}

/// Ask the running player. A connect error means nobody is listening. `WouldBlock` means one is and it didn't answer in time.
pub fn send(command: &str) -> std::io::Result<String> {
    let mut s = UnixStream::connect(path())?;
    s.set_read_timeout(Some(Duration::from_secs(2)))?;
    s.set_write_timeout(Some(Duration::from_secs(5)))?;
    writeln!(s, "{command}")?;
    let mut reply = String::new();
    s.read_to_string(&mut reply)?;
    Ok(reply)
}

/// Become the only player, until this process dies however it dies. Err is the pid of the one that already is.
/// A socket can't promise this: a player that is alive but not answering looks the same as none.
pub fn claim() -> Result<(), String> {
    let path = path().with_extension("lock");
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    // The system drops the lock when the process ends, so it is kept open and never closed.
    claim_at(&path).map(std::mem::forget)
}

fn claim_at(path: &Path) -> Result<Option<File>, String> {
    // No lock file means no promise, and a player that starts beats one that never can.
    let Ok(mut f) = File::options().read(true).write(true).create(true).truncate(false).open(path) else { return Ok(None) };
    if let Err(TryLockError::WouldBlock) = f.try_lock() {
        let mut pid = String::new();
        let _ = f.read_to_string(&mut pid);
        return Err(pid.trim().to_string());
    }
    let _ = f.set_len(0);
    let _ = write!(f, "{}", std::process::id());
    Ok(Some(f))
}

/// Become the running player. Commands arrive as events on the main thread.
pub fn serve(tx: Sender<Event>) {
    let path = path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::remove_file(&path); // only the holder of the lock gets here, so whatever is there is a dead player's
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) => return crate::log::note("ctl_failed", serde_json::json!({ "why": e.to_string() })),
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
            let Ok(clone) = stream.try_clone() else { continue };
            let mut line = Vec::new();
            // Local input, but still input: one short line, and only known words get through. `window` may say how.
            let mut reader = BufReader::new(clone);
            if (&mut reader).take(32).read_until(b'\n', &mut line).is_err() { continue; }
            if line.starts_with(b"import ") && !line.ends_with(b"\n") {
                if reader.take(crate::library::LIMIT + 8).read_until(b'\n', &mut line).is_err() { continue; }
            }
            if !line.ends_with(b"\n") { continue; }
            let Ok(line) = std::str::from_utf8(&line) else { continue };
            let command = line.trim();
            if command == "export" || command.starts_with("import ") || COMMANDS.contains(&command.split(' ').next().unwrap_or_default()) {
                let _ = tx.send(Event::Ctl(command.to_string(), stream));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_numeric_controls() {
        for (word, max) in [("volume", 100), ("rewind", 600), ("sleep", 1440)] {
            assert!(valid(word, "0") && valid(word, &max.to_string()));
            assert!(!valid(word, &(max + 1).to_string()));
            assert!(!valid(word, "-1") && !valid(word, ""));
        }
        assert!(valid("alerts", "artists") && !valid("alerts", "random"));
    }

    #[test]
    fn one_player_holds_the_lock_until_it_is_gone() {
        let path = std::env::temp_dir().join(format!("bliksem-test-{}.lock", std::process::id()));
        let first = claim_at(&path).unwrap();
        assert!(first.is_some());
        assert_eq!(claim_at(&path).unwrap_err(), std::process::id().to_string(), "the second one is told who has it");
        drop(first);
        assert!(claim_at(&path).is_ok(), "free again once the holder is gone");
        let _ = std::fs::remove_file(&path);
    }
}
