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

/// An open Matroska file and the track holding a stream's objects, if it has any.
pub struct ObjectSource {
    pub mkv: Mkv,
    pub track: u64,
    pub codec: Codec,
}

/// Opens a file to read a stream's objects from: only Matroska files, and only
/// TrueHD and Dolby Digital Plus tracks can carry them.
pub fn object_source(path: &str, stream: &AudioStream) -> Option<ObjectSource> {
    let is_matroska = [".mkv", ".mka", ".webm"]
        .iter()
        .any(|ext| path.to_lowercase().ends_with(ext));
    if !is_matroska || !matches!(stream.codec.as_str(), "truehd" | "eac3") {
        return None;
    }
    let mkv = Mkv::open(std::path::Path::new(path)).ok()?;
    // Matroska lists its tracks in the order ffmpeg numbers the streams.
    let track = mkv.tracks.get(stream.index)?;
    let codec = Codec::of(&track.codec)?;
    let number = track.number;
    Some(ObjectSource {
        mkv,
        track: number,
        codec,
    })
}

/// Whether a stream carries Atmos objects, read from the track itself: a few
/// seconds from a little way in. (Older ffprobes, such as Debian 12's ffmpeg 5.1,
/// don't say "Atmos" in a TrueHD track's profile, so that can't be relied on.)
pub fn has_objects(path: &str, stream: &AudioStream, duration: Option<f64>) -> bool {
    let Some(mut source) = object_source(path, stream) else {
        return false;
    };
    let from = duration.map_or(60.0, |d| (d / 2.0).min(60.0));
    crate::objects::read_window(
        &mut source.mkv,
        source.track,
        source.codec,
        from,
        from + 3.0,
    )
    .is_ok_and(|window| window.objects > 0)
}
