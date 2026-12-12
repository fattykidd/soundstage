//! What's in a file: its audio streams, from ffprobe, and the open file for
//! reading objects from (`objects.rs`).

use serde::{Deserialize, Serialize};
use tokio::process::Command;

use crate::mkv::Mkv;
use crate::objects::Codec;

/// One of a file's audio streams.
#[derive(Debug, Clone, Serialize)]
pub struct AudioStream {
    /// Its index among all the file's streams (ffmpeg's, and Jellyfin's).
    pub index: usize,
    pub codec: String,
    /// "Dolby TrueHD + Dolby Atmos", "DTS-HD MA"…
    pub profile: String,
    pub channels: usize,
    /// ffmpeg's name for its layout: "7.1", "5.1(side)"…
    pub layout: String,
}

impl Kind {
    /// The badges the page shows for a stream: "Dolby TrueHD Atmos", "7.1";
    /// "DTS:X", "7.1.4+1", "DTS-HD MA"; "DTS-HD MA", "5.1".
    pub fn badges(&self, stream: &AudioStream) -> Vec<String> {
        match self {
            Kind::DtsX { format, .. } => {
                // "DTS:X 7.1.4+1 (DTS-HD MA)"
                let (name, carrier) = format.split_once(" (").unwrap_or((format, ""));
                let mut badges: Vec<String> = name.split(' ').map(str::to_string).collect();
                if !carrier.is_empty() {
                    badges.push(carrier.trim_end_matches(')').to_string());
                }
                badges
            }
            _ => {
                let described = stream.describe();
                match described.rsplit_once(' ') {
                    Some((name, layout)) => vec![name.to_string(), layout.to_string()],
                    None => vec![described],
                }
            }
        }
    }
}

impl AudioStream {
    /// "Dolby TrueHD Atmos 7.1", "DTS-HD MA 5.1": what the page shows.
    pub fn describe(&self) -> String {
        let name = match (self.codec.as_str(), self.profile.as_str()) {
            ("truehd", p) if p.contains("Atmos") => "Dolby TrueHD Atmos".to_string(),
            ("truehd", _) => "Dolby TrueHD".to_string(),
            ("eac3", p) if p.contains("Atmos") => "Dolby Digital Plus Atmos".to_string(),
            ("eac3", _) => "Dolby Digital Plus".to_string(),
            ("ac3", _) => "Dolby Digital".to_string(),
            ("dts", p) if !p.is_empty() => p.to_string(),
            (codec, _) => codec.to_uppercase(),
        };
        let layout = self.layout.split('(').next().unwrap_or_default();
        format!("{name} {layout}").trim().to_string()
    }
}

#[derive(Deserialize)]
struct Probe {
    #[serde(default)]
    streams: Vec<ProbeStream>,
    format: Option<ProbeFormat>,
}

#[derive(Deserialize)]
struct ProbeFormat {
    duration: Option<String>,
}

/// What ffprobe says about a file.
pub struct FileInfo {
    pub audio: Vec<AudioStream>,
    /// Its length in seconds, where known.
    pub duration: Option<f64>,
}

#[derive(Deserialize)]
struct ProbeStream {
    index: usize,
    #[serde(default)]
    codec_type: String,
    #[serde(default)]
    codec_name: String,
    #[serde(default)]
    profile: String,
    #[serde(default)]
    channels: usize,
    #[serde(default)]
    channel_layout: String,
}

/// A file's audio streams and length.
pub async fn probe(ffprobe: &str, path: &str) -> std::io::Result<FileInfo> {
    let output = Command::new(ffprobe)
        .args(["-v", "error", "-show_entries"])
        .arg("stream=index,codec_type,codec_name,profile,channels,channel_layout:format=duration")
        .args(["-of", "json", path])
        .kill_on_drop(true)
        .output()
        .await?;
    let parsed: Probe = serde_json::from_slice(&output.stdout)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    if !output.status.success() {
        return Err(std::io::Error::other(format!(
            "ffprobe couldn't read {path}"
        )));
    }
    let audio = parsed
        .streams
        .into_iter()
        .filter(|s| s.codec_type == "audio")
        .map(|s| AudioStream {
            index: s.index,
            codec: s.codec_name,
            profile: s.profile,
            channels: s.channels,
            layout: s.channel_layout,
        })
        .collect();
    let duration = parsed
        .format
        .and_then(|f| f.duration)
        .and_then(|d| d.parse().ok());
    Ok(FileInfo { audio, duration })
}

/// What a stream holds beyond its channels, which decides how it's read.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// Channels only: levels from ffmpeg (`levels.rs`).
    Channels,
    /// Dolby Atmos: objects from its metadata (`objects.rs`), levels from ffmpeg.
    Atmos(Codec),
    /// DTS:X: heights, objects and levels from its lossless decode (`dts.rs`).
    DtsX {
        /// "DTS:X 7.1.4 (DTS-HD MA)".
        format: String,
        /// Its layout carries objects, not only heights.
        has_objects: bool,
        experimental: bool,
    },
}

/// An open Matroska file, and the track a stream is in.
pub struct TrackSource {
    pub mkv: Mkv,
    pub track: u64,
    /// Matroska's codec ID: "A_TRUEHD", "A_DTS"…
    pub codec_id: String,
}

/// Opens the track a stream is in, for the streams read from the file itself:
/// TrueHD, Dolby Digital Plus and DTS, in Matroska files.
pub fn track_source(path: &str, stream: &AudioStream) -> Option<TrackSource> {
    let is_matroska = [".mkv", ".mka", ".webm"]
        .iter()
        .any(|ext| path.to_lowercase().ends_with(ext));
    if !is_matroska || !matches!(stream.codec.as_str(), "truehd" | "eac3" | "dts") {
        return None;
    }
    let mkv = Mkv::open(std::path::Path::new(path)).ok()?;
    // Matroska lists its tracks in the order ffmpeg numbers the streams.
    let track = mkv.tracks.get(stream.index)?;
    let (track, codec_id) = (track.number, track.codec.clone());
    Some(TrackSource {
        mkv,
        track,
        codec_id,
    })
}

/// What a stream holds, read from the track itself: a few seconds from a
/// little way in. (ffprobe's profile can't be relied on for this: Debian 12's
/// ffmpeg 5.1, for one, doesn't say "Atmos" for a TrueHD track.)
pub fn kind(path: &str, stream: &AudioStream, duration: Option<f64>) -> Kind {
    let Some(mut source) = track_source(path, stream) else {
        return Kind::Channels;
    };
    let from = duration.map_or(60.0, |d| (d / 2.0).min(60.0));
    if let Some(codec) = Codec::of(&source.codec_id) {
        let objects =
            crate::objects::read_window(&mut source.mkv, source.track, codec, from, from + 3.0);
        return match objects {
            Ok(window) if window.objects > 0 => Kind::Atmos(codec),
            _ => Kind::Channels,
        };
    }
    if source.codec_id == "A_DTS" {
        let window = crate::dts::read_window(&mut source.mkv, source.track, from, 1.0);
        if let Ok(crate::dts::DtsWindow {
            format: Some(format),
            has_objects,
            experimental,
            ..
        }) = window
        {
            return Kind::DtsX {
                format,
                has_objects,
                experimental,
            };
        }
    }
    Kind::Channels
}
