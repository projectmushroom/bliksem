//! The GitHub release is the authority for both the version and the asset digest.
//! Only installation contacts the download endpoint. A check never installs.
use serde_json::Value;
use std::io::{self, Error};
use std::time::Duration;

#[cfg(target_os = "linux")]
pub use crate::linux_update::Prepared;
#[cfg(target_os = "macos")]
pub use crate::mac_update::Prepared;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const API: &str = "https://api.github.com/repos/projectmushroom/bliksem/releases";
pub const EVERY: Duration = Duration::from_secs(6 * 60 * 60);

fn parts(v: &str) -> Option<Vec<u32>> {
    if v.len() > 16 || !v.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    let nums = v
        .split('.')
        .map(|p| p.parse().ok())
        .collect::<Option<Vec<_>>>()?;
    (2..=3).contains(&nums.len()).then_some(nums)
}

pub fn newer(remote: &str, ours: &str) -> bool {
    matches!((parts(remote), parts(ours)), (Some(r), Some(o)) if r > o)
}

pub fn asset(version: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("BLIKSEM-{version}.dmg")
    } else {
        format!("BLIKSEM-{version}-omarchy.tar.gz")
    }
}

fn stable(data: &Value) -> io::Result<&str> {
    let version = data["tag_name"]
        .as_str()
        .and_then(|s| s.strip_prefix('v'))
        .filter(|v| parts(v).is_some_and(|p| p.len() == 3));
    if data["draft"] != false || data["prerelease"] != false {
        return Err(Error::other("release is not stable"));
    }
    version.ok_or_else(|| Error::other("invalid release version"))
}

fn digest(data: &Value, version: &str) -> io::Result<String> {
    if stable(data)? != version {
        return Err(Error::other("wrong release tag"));
    }
    let name = asset(version);
    data["assets"]
        .as_array()
        .and_then(|assets| assets.iter().find(|a| a["name"] == name))
        .and_then(|a| a["digest"].as_str()?.strip_prefix("sha256:"))
        .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .map(str::to_ascii_lowercase)
        .ok_or_else(|| Error::other("missing release asset or SHA-256 digest"))
}

fn metadata(url: &str) -> io::Result<Value> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .https_only(url.starts_with("https:"))
        .build()
        .into();
    let bytes = agent
        .get(url)
        .header("User-Agent", concat!("BLIKSEM/", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(Error::other)?
        .body_mut()
        .with_config()
        .limit(2 * 1024 * 1024)
        .read_to_vec()
        .map_err(Error::other)?;
    Ok(serde_json::from_slice(&bytes)?)
}

pub fn latest() -> io::Result<Option<String>> {
    // Developer fixtures can exercise discovery, never provide executable code.
    let url = std::env::var("BLIKSEM_UPDATE_URL").unwrap_or_else(|_| format!("{API}/latest"));
    let data = metadata(&url)?;
    let version = stable(&data)?;
    if !newer(version, VERSION) {
        return Ok(None);
    }
    digest(&data, version)?;
    Ok(Some(version.to_owned()))
}

pub fn prepare(version: &str) -> io::Result<Prepared> {
    if !newer(version, VERSION) || std::env::var_os("BLIKSEM_UPDATE_URL").is_some() {
        return Err(Error::other("cannot install this update"));
    }
    // An independent visualizer may still be running from the previous
    // installation after another instance completed its swap.
    if std::env::current_exe()?.ancestors().any(|p| {
        p.file_name()
            .is_some_and(|name| name.as_encoded_bytes().starts_with(b".BLIKSEM-backup."))
    }) {
        return Err(Error::other("player already replaced, reopen it"));
    }
    let data = metadata(&format!("{API}/tags/v{version}"))?;
    let hash = digest(&data, version)?;
    Prepared::prepare(version, &hash)
}

#[derive(Default, Debug, PartialEq, Eq)]
pub enum State {
    #[default]
    Idle,
    Checking,
    Current,
    CheckFailed,
    Available(String),
    Installing(String),
    Failed(String),
}

impl State {
    pub fn version(&self) -> Option<&str> {
        match self {
            Self::Available(v) | Self::Installing(v) | Self::Failed(v) => Some(v),
            _ => None,
        }
    }
    pub fn busy(&self) -> bool {
        matches!(self, Self::Checking | Self::Installing(_))
    }
    pub fn label(&self) -> String {
        use crate::copy;
        match self {
            Self::Idle => "[ CHECK UPDATE ]".into(),
            Self::Checking => "[ CHECKING... ]".into(),
            Self::Current => format!("[ CURRENT {VERSION} / CHECK ]"),
            Self::CheckFailed => "[ CHECK FAILED. RETRY ]".into(),
            Self::Available(v) => format!("[ {} {v} ]", copy::NEW_VERSION),
            Self::Installing(_) => copy::UPDATING.into(),
            Self::Failed(_) => copy::UPDATE_FAILED.into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_higher_plain_version_is_newer() {
        assert!(newer("0.5.1", "0.5.0"));
        assert!(newer("0.10.0", "0.9.9"));
        assert!(newer("1.0", "0.9.9"));
        for v in [
            "0.5.0",
            "0.4.9",
            "0.6.0; rm -rf",
            "",
            "1.1.1.1",
            "1..1",
            "1.0.0-beta",
        ] {
            assert!(!newer(v, "0.5.0"));
        }
    }

    #[test]
    fn only_a_matching_stable_asset_is_eligible() {
        let mut data = serde_json::json!({"tag_name":"v1.2.3","draft":false,"prerelease":false,
            "assets":[{"name":asset("1.2.3"),"digest":format!("sha256:{}", "A".repeat(64))}]});
        assert_eq!(digest(&data, "1.2.3").unwrap(), "a".repeat(64));
        assert!(digest(&data, "1.2.4").is_err());
        for field in ["draft", "prerelease"] {
            data[field] = true.into();
            assert!(digest(&data, "1.2.3").is_err());
            data[field] = false.into();
        }
        data["assets"][0]["digest"] = "sha256:bad".into();
        assert!(digest(&data, "1.2.3").is_err());
        data["tag_name"] = "v1.2.3/evil".into();
        assert!(stable(&data).is_err());
    }
}
