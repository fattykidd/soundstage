//! What's playing, from Jellyfin's sessions: the file, the audio stream chosen,
//! and how far in it is.
//!
//! Jellyfin only hears where a player is when the player reports it (JellyELEC
//! every 10 seconds, and on pause and seek), so between reports the position
//! is carried forward by the clock (`Position`).

use serde::Deserialize;
use std::time::Instant;

const TICKS_PER_SECOND: f64 = 10_000_000.0;

pub struct Jellyfin {
    http: reqwest::Client,
    url: String,
    api_key: String,
    /// Only sessions whose device or client name contains this, if set.
    follow: Option<String>,
}

/// A movie or episode playing in a session.
#[derive(Debug, Clone, PartialEq)]
pub struct NowPlaying {
    pub item_id: String,
    pub title: String,
    /// The file, as Jellyfin sees it.
    pub path: String,
    /// The audio stream's index among the file's streams.
    pub audio_stream: Option<usize>,
    pub position: f64,
    pub paused: bool,
    pub device: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Session {
    #[serde(default)]
    device_name: String,
    #[serde(default)]
    client: String,
    now_playing_item: Option<Item>,
    play_state: Option<PlayState>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Item {
    id: String,
    #[serde(default)]
    name: String,
    series_name: Option<String>,
    parent_index_number: Option<u32>,
    index_number: Option<u32>,
    #[serde(rename = "Type", default)]
    kind: String,
    #[serde(default)]
    media_sources: Vec<MediaSource>,
    path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct MediaSource {
    id: String,
    path: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct PlayState {
    position_ticks: Option<i64>,
    #[serde(default)]
    is_paused: bool,
    audio_stream_index: Option<i64>,
    media_source_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Items {
    items: Vec<Item>,
}

impl Jellyfin {
    pub fn new(url: &str, api_key: &str, follow: Option<String>) -> Jellyfin {
        Jellyfin {
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(10))
                .build()
                .expect("HTTP client"),
            url: url.trim_end_matches('/').to_string(),
            api_key: api_key.to_string(),
            follow: follow.map(|f| f.to_lowercase()),
        }
    }

    /// The movie or episode playing now, in the first session that matches.
    pub async fn now_playing(&self) -> Result<Option<NowPlaying>, reqwest::Error> {
        let sessions: Vec<Session> = self.get("/Sessions?activeWithinSeconds=120").await?;
        let session = sessions.into_iter().find(|s| {
            let video = s
                .now_playing_item
                .as_ref()
                .is_some_and(|i| i.kind == "Movie" || i.kind == "Episode");
            let followed = self.follow.as_ref().is_none_or(|f| {
                s.device_name.to_lowercase().contains(f) || s.client.to_lowercase().contains(f)
            });
            video && followed
        });
        let Some(session) = session else {
            return Ok(None);
        };
        let (Some(item), Some(state)) = (session.now_playing_item, session.play_state) else {
            return Ok(None);
        };

        let path = match self
            .source_path(&item.id, state.media_source_id.as_deref())
            .await?
        {
            Some(path) => path,
            None => match item.path.clone() {
                Some(path) => path,
                None => return Ok(None),
            },
        };
        Ok(Some(NowPlaying {
            title: title(&item),
            item_id: item.id,
            path,
            audio_stream: state
                .audio_stream_index
                .and_then(|i| usize::try_from(i).ok()),
            position: state.position_ticks.unwrap_or(0) as f64 / TICKS_PER_SECOND,
            paused: state.is_paused,
            device: session.device_name,
        }))
    }

    /// The file behind one of an item's versions (or its first).
    async fn source_path(
        &self,
        item_id: &str,
        source_id: Option<&str>,
    ) -> Result<Option<String>, reqwest::Error> {
        let items: Items = self
            .get(&format!("/Items?ids={item_id}&fields=Path,MediaSources"))
            .await?;
        let Some(item) = items.items.into_iter().next() else {
            return Ok(None);
        };
        let source = item
            .media_sources
            .iter()
            .find(|s| Some(s.id.as_str()) == source_id)
            .or(item.media_sources.first());
        Ok(source.and_then(|s| s.path.clone()).or(item.path))
    }

    async fn get<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T, reqwest::Error> {
        self.http
            .get(format!("{}{path}", self.url))
            .header(
                "Authorization",
                format!("MediaBrowser Token=\"{}\"", self.api_key),
            )
            .send()
            .await?
            .error_for_status()?
            .json()
            .await
    }
}

/// "Ready Player One", or "Andor · S1 E3 · Reckoning".
fn title(item: &Item) -> String {
    match (
        &item.series_name,
        item.parent_index_number,
        item.index_number,
    ) {
        (Some(series), Some(season), Some(episode)) => {
            format!("{series} · S{season} E{episode} · {}", item.name)
        }
        _ => item.name.clone(),
    }
}

/// Where playback is, carried forward by the clock between Jellyfin's reports.
#[derive(Debug, Clone, Copy)]
pub struct Position {
    reported: f64,
    at: Instant,
    paused: bool,
}

impl Position {
    pub fn new(reported: f64, paused: bool) -> Position {
        Position {
            reported,
            at: Instant::now(),
            paused,
        }
    }

    /// Takes a new report: only a changed position or pause moves the anchor,
    /// so the clock keeps running between reports.
    pub fn update(&mut self, reported: f64, paused: bool) {
        if reported != self.reported || paused != self.paused {
            *self = Position::new(reported, paused);
        }
    }

    pub fn now(&self) -> f64 {
        if self.paused {
            self.reported
        } else {
            self.reported + self.at.elapsed().as_secs_f64()
        }
    }

    pub fn paused(&self) -> bool {
        self.paused
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_episode_is_named_with_its_series_and_number() {
        let item: Item = serde_json::from_str(
            r#"{"Id":"1","Name":"Reckoning","SeriesName":"Andor","ParentIndexNumber":1,"IndexNumber":3,"Type":"Episode"}"#,
        )
        .unwrap();
        assert_eq!(title(&item), "Andor · S1 E3 · Reckoning");
    }

    #[test]
    fn the_position_runs_on_between_reports_and_stops_when_paused() {
        let mut position = Position::new(100.0, false);
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(position.now() > 100.04);
        // The same report again doesn't move it back.
        position.update(100.0, false);
        assert!(position.now() > 100.04);
        position.update(120.0, true);
        assert_eq!(position.now(), 120.0);
    }
}
