//! Keyboard settings, credentials and channel lists stay on the device.
use crate::app::{self, Heard, Liked, Saved};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{self, Read};

pub const LIMIT: u64 = 16 * 1024 * 1024;
type Counters = HashMap<String, HashMap<String, u64>>;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Sources {
    id: String,
    others: Counters,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Library {
    version: u8,
    likes: Vec<Liked>,
    heard: Vec<Heard>,
    seconds: Counters,
}

fn snapshot(saved: &mut Saved) -> Library {
    if saved.sources.id.is_empty() {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        saved.sources.id = format!("{:x}-{:x}", now.as_nanos(), std::process::id());
    }
    // Old releases kept just the aggregate. Everything not imported was earned here.
    let mut own = saved.seconds.clone();
    let mut seconds = saved.sources.others.clone();
    for counters in seconds.values() {
        for (channel, n) in counters {
            if let Some(value) = own.get_mut(channel) {
                *value = value.saturating_sub(*n);
            }
        }
    }
    seconds.insert(saved.sources.id.clone(), own);
    Library { version: 1, seconds, likes: saved.likes.clone(), heard: saved.heard.clone() }
}

fn merge(saved: &mut Saved, other: Library) -> io::Result<()> {
    if other.version != 1 {
        return Err(io::Error::other("unsupported library version"));
    }
    // A device's total can only grow. Taking the maximum per source makes
    // repeated transfers and round trips count each second exactly once.
    let mut sources = snapshot(saved).seconds;
    for (device, incoming) in other.seconds {
        let source = sources.entry(device).or_default();
        for (channel, n) in incoming {
            let count = source.entry(channel).or_default();
            *count = (*count).max(n);
        }
    }
    let mut seconds = HashMap::new();
    let mut total = 0u64;
    for counters in sources.values() {
        for (channel, n) in counters {
            total = total.checked_add(*n).ok_or_else(|| io::Error::other("invalid listening time"))?;
            *seconds.entry(channel.clone()).or_insert(0u64) += n;
        }
    }
    if total > i64::MAX as u64 {
        return Err(io::Error::other("invalid listening time"));
    }
    sources.remove(&saved.sources.id);
    saved.sources.others = sources;
    saved.seconds = seconds;
    let mut ids: HashSet<_> = saved.likes.iter().map(|l| l.id).collect();
    for mut item in other.likes {
        if ids.insert(item.id) {
            item.apple = item
                .apple
                .map(|s| s.replacen("music://", "https://", 1))
                .filter(|s| s.starts_with("https://music.apple.com/") || s.starts_with("https://itunes.apple.com/"))
                .map(|s| crate::di::music_link(&s));
            item.apple_state = if item.apple.is_some() { "found" } else { "none" }.into();
            saved.likes.push(item);
        }
    }
    saved.likes.sort_by(|a, b| b.date.total_cmp(&a.date));
    saved.heard.extend(other.heard);
    saved.heard.sort_by(|a, b| a.date.total_cmp(&b.date));
    let mut seen = HashSet::new();
    saved.heard.retain(|h| seen.insert((h.track_id, h.channel.clone(), (h.date * 1000.0).round() as i64)));
    saved.heard.drain(..saved.heard.len().saturating_sub(app::HEARD_CAP));
    Ok(())
}

pub fn transfer(saved: &mut Saved, dir: &std::path::Path, command: &str) -> io::Result<String> {
    let mut next = saved.clone();
    let reply = if command == "export" {
        let json = serde_json::to_string(&snapshot(&mut next))?;
        if json.len() as u64 > LIMIT {
            return Err(io::Error::other("library exceeds 16 MiB"));
        }
        json
    } else {
        let json = command.strip_prefix("import ").ok_or_else(|| io::Error::other("missing library"))?;
        merge(&mut next, serde_json::from_str(json)?)?;
        format!("{} likes, {} listens", next.likes.len(), next.heard.len())
    };
    app::store(dir, &next)?;
    *saved = next;
    Ok(reply)
}

pub fn run(word: &str) -> io::Result<String> {
    let command = if word == "import" {
        let mut input = Vec::new();
        io::stdin().take(LIMIT + 2).read_to_end(&mut input)?;
        if input.len() as u64 > LIMIT + 1 {
            return Err(io::Error::other("library exceeds 16 MiB"));
        }
        let library: Library = serde_json::from_slice(&input)?;
        format!("import {}", serde_json::to_string(&library)?)
    } else {
        word.to_string()
    };
    match crate::ctl::send(&command) {
        Ok(reply) if reply.trim().is_empty() => Err(io::Error::other("player does not support library transfer")),
        Ok(reply) if reply.starts_with("error:") => Err(io::Error::other(reply)),
        Ok(reply) => Ok(reply.trim_end().into()),
        Err(e) if matches!(e.kind(), io::ErrorKind::ConnectionRefused | io::ErrorKind::NotFound) => {
            crate::ctl::claim().map_err(|_| io::Error::other("player busy"))?;
            let dir = app::data_dir();
            let mut saved = match std::fs::read(dir.join("state.json")) {
                Ok(data) => serde_json::from_slice(&data)?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => app::load(&dir),
                Err(e) => return Err(e),
            };
            transfer(&mut saved, &dir, &command)
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trips_merge_without_leaking_keys_or_multiplying_time() {
        let mut a = app::App::demo().saved;
        a.key = "secret".into();
        a.heard.push(Heard {
            track_id: 1,
            channel: "Techno".into(),
            artist: "A".into(),
            title: "B".into(),
            date: 1.5,
            art: None,
        });
        let mut b = Saved::default();
        b.seconds.insert("techno".into(), 5);
        let mut packet = snapshot(&mut a);
        assert!(!serde_json::to_string(&packet).unwrap().contains("secret"));
        packet.likes[0].apple = Some("file:///bad".into());
        merge(&mut b, packet).unwrap();
        assert_eq!(b.likes[0].apple, None);
        merge(&mut b, snapshot(&mut a)).unwrap();
        assert_eq!(b.seconds["techno"], 15125);
        *b.seconds.get_mut("techno").unwrap() += 10;
        merge(&mut a, snapshot(&mut b)).unwrap();
        merge(&mut b, snapshot(&mut a)).unwrap();
        assert_eq!(a.seconds["techno"], 15135);
        assert_eq!(a.seconds, b.seconds);
        assert_eq!((a.likes.len(), a.heard.len()), (1, 1));
        assert_eq!(a.key, "secret");
    }
}
