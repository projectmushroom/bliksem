//! Opt in with an environment variable. The token never enters the library or player log.
use crate::di::Track;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Default)]
pub struct Listen {
    id: Option<i64>,
    started: u64,
    seconds: u32,
}

impl Listen {
    /// DI's current track has no reliable duration, so use the four-minute rule.
    pub fn tick(&mut self, track: &Track, now: u64) -> Option<Value> {
        if self.id != Some(track.id) {
            *self = Self { id: Some(track.id), started: now, seconds: 0 };
        }
        self.seconds = self.seconds.saturating_add(1);
        if self.seconds != 240 || track.artist().trim().is_empty() || track.title().trim().is_empty() {
            return None;
        }
        Some(json!({
            "listen_type": "single",
            "payload": [{
                "listened_at": self.started,
                "track_metadata": {
                    "artist_name": track.artist(),
                    "track_name": track.title(),
                    "additional_info": { "media_player": "BLIKSEM", "music_service": "di.fm" }
                }
            }]
        }))
    }
}

pub fn submit(token: &str, data: Value) {
    let agent: ureq::Agent =
        ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(10))).max_redirects(0).build().into();
    let ok = agent
        .post("https://api.listenbrainz.org/1/submit-listens")
        .header("Authorization", format!("Token {token}"))
        .header("Content-Type", "application/json")
        .send(data.to_string().as_bytes())
        .is_ok_and(|r| r.status().is_success());
    crate::log::note("listenbrainz", json!({ "ok": ok }));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_short_plays_or_repeat_submissions() {
        let mut listen = Listen::default();
        let track = Track::new(1, "Artist", "Song");
        listen.tick(&Track::new(2, "Other", "Track"), 1);
        for i in 0..239 {
            assert!(listen.tick(&track, 100 + i).is_none());
        }
        let data = listen.tick(&track, 339).unwrap();
        assert_eq!(data["payload"][0]["listened_at"], 100);
        assert_eq!(data["payload"][0]["track_metadata"]["track_name"], "Song");
        assert!(listen.tick(&track, 340).is_none());
    }
}
