//! How loud each of a track's channels is, a few seconds at a time.
//!
//! Channel-based tracks (5.1, 7.1 and so on) carry no positions, so the
//! sound is decoded with ffmpeg and each channel's level measured, LEVELS_PER_SECOND
//! times a second. An Atmos TrueHD track decodes to its 7.1 base, so its
//! speakers light up too while its objects move (`objects.rs`).
//!
//! Nothing is played: the decoded sound is measured and thrown away.

use serde::Serialize;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

/// Levels measured per second.
pub const LEVELS_PER_SECOND: u32 = 25;
/// The quietest level reported, in dB below full scale; anything quieter is this.
const FLOOR_DB: f32 = -90.0;

/// A speaker of the track's layout, by name and place in the room.
#[derive(Debug, Serialize, Clone, PartialEq)]
pub struct Speaker {
    pub name: &'static str,
    /// x (-1 left … 1 right), y (-1 back … 1 front), z (0 ear height … 1 ceiling).
    pub at: [f32; 3],
}

/// A stretch of a track's channel levels.
#[derive(Debug, Serialize)]
pub struct LevelWindow {
    pub from: f64,
    pub to: f64,
    pub rate: u32,
    pub speakers: Vec<Speaker>,
    /// Per moment (1/rate seconds apart, from `from`): each speaker's level in dB.
    pub levels: Vec<Vec<f32>>,
}

/// Decodes `from..from+seconds` of a file's stream (its index among the file's
/// streams) and measures its channels, laid out as `layout` (ffmpeg's name).
pub async fn read_window(
    ffmpeg: &str,
    path: &str,
    stream: usize,
    layout: &str,
    channels: usize,
    from: f64,
    seconds: f64,
) -> std::io::Result<LevelWindow> {
    let mut child = Command::new(ffmpeg)
        .args([
            "-v",
            "error",
            "-nostdin",
            "-ss",
            &format!("{from:.3}"),
            "-i",
            path,
        ])
        .args([
            "-map",
            &format!("0:{stream}"),
            "-t",
            &format!("{seconds:.3}"),
        ])
        .args(["-f", "f32le", "-ar", "48000", "-"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let mut pcm = Vec::new();
    child
        .stdout
        .take()
        .expect("piped")
        .read_to_end(&mut pcm)
        .await?;
    child.wait().await?;

    let channels = channels.max(1);
    let per_moment = (48_000 / LEVELS_PER_SECOND) as usize * channels;
    let samples: Vec<f32> = pcm
        .chunks_exact(4)
        .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect();
    let levels = samples
        .chunks(per_moment)
        .filter(|chunk| chunk.len() == per_moment)
        .map(|chunk| {
            (0..channels)
                .map(|c| {
                    let sum: f32 = chunk.iter().skip(c).step_by(channels).map(|s| s * s).sum();
                    let rms = (sum / (per_moment / channels) as f32).sqrt();
                    (20.0 * rms.max(1e-9).log10()).max(FLOOR_DB)
                })
                .collect()
        })
        .collect();
    Ok(LevelWindow {
        from,
        to: from + seconds,
        rate: LEVELS_PER_SECOND,
        speakers: speakers(layout, channels),
        levels,
    })
}

/// The speakers of an ffmpeg channel layout, in the order ffmpeg decodes them.
pub fn speakers(layout: &str, channels: usize) -> Vec<Speaker> {
    let names: &[&str] = match layout {
        "mono" => &["FC"],
        "stereo" | "downmix" => &["FL", "FR"],
        "2.1" => &["FL", "FR", "LFE"],
        "3.0" => &["FL", "FR", "FC"],
        "3.1" => &["FL", "FR", "FC", "LFE"],
        "4.0" => &["FL", "FR", "FC", "BC"],
        "quad" => &["FL", "FR", "BL", "BR"],
        "quad(side)" => &["FL", "FR", "SL", "SR"],
        "4.1" => &["FL", "FR", "FC", "LFE", "BC"],
        "5.0" => &["FL", "FR", "FC", "BL", "BR"],
        "5.0(side)" => &["FL", "FR", "FC", "SL", "SR"],
        "5.1" => &["FL", "FR", "FC", "LFE", "BL", "BR"],
        "5.1(side)" => &["FL", "FR", "FC", "LFE", "SL", "SR"],
        "6.0" => &["FL", "FR", "FC", "BC", "SL", "SR"],
        "6.1" => &["FL", "FR", "FC", "LFE", "BC", "SL", "SR"],
        "7.0" => &["FL", "FR", "FC", "BL", "BR", "SL", "SR"],
        "7.1" => &["FL", "FR", "FC", "LFE", "BL", "BR", "SL", "SR"],
        "7.1(wide)" => &["FL", "FR", "FC", "LFE", "BL", "BR", "FLC", "FRC"],
        "7.1(wide-side)" => &["FL", "FR", "FC", "LFE", "FLC", "FRC", "SL", "SR"],
        _ => &[],
    };
    // A 5.1 or quad's "back" pair are its surrounds: placed beside and a little
    // behind the seat, as in most rooms.
    let surround_back = !names.contains(&"SL");
    let mut out: Vec<Speaker> = names
        .iter()
        .map(|name| speaker(name, surround_back))
        .collect();
    // A layout without a name here: the channels, unplaced, in a row at the front.
    if out.len() != channels {
        out = (0..channels)
            .map(|i| Speaker {
                name: "",
                at: [-1.0 + 2.0 * (i as f32 + 0.5) / channels as f32, 1.0, 0.0],
            })
            .collect();
    }
    out
}

fn speaker(name: &str, surround_back: bool) -> Speaker {
    let (label, at) = match name {
        "FL" => ("L", [-1.0, 1.0, 0.0]),
        "FR" => ("R", [1.0, 1.0, 0.0]),
        "FC" => ("C", [0.0, 1.0, 0.0]),
        "LFE" => ("LFE", [-0.5, 0.88, 0.0]),
        "FLC" => ("Lc", [-0.5, 1.0, 0.0]),
        "FRC" => ("Rc", [0.5, 1.0, 0.0]),
        "SL" => ("Ls", [-1.0, 0.0, 0.0]),
        "SR" => ("Rs", [1.0, 0.0, 0.0]),
        "BL" if surround_back => ("Ls", [-1.0, -0.3, 0.0]),
        "BR" if surround_back => ("Rs", [1.0, -0.3, 0.0]),
        "BL" => ("Lb", [-0.6, -1.0, 0.0]),
        "BR" => ("Rb", [0.6, -1.0, 0.0]),
        "BC" => ("Cb", [0.0, -1.0, 0.0]),
        _ => ("", [0.0, 1.0, 0.0]),
    };
    Speaker { name: label, at }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_5_1_side_layout_has_side_surrounds() {
        let names: Vec<_> = speakers("5.1(side)", 6).iter().map(|s| s.name).collect();
        assert_eq!(names, ["L", "R", "C", "LFE", "Ls", "Rs"]);
    }

    #[test]
    fn a_7_1_layout_has_back_surrounds() {
        let speakers = speakers("7.1", 8);
        assert_eq!(speakers[4].name, "Lb");
        assert_eq!(speakers[6].name, "Ls");
    }

    #[test]
    fn an_unknown_layout_still_gives_every_channel() {
        assert_eq!(speakers("hexadecagonal", 16).len(), 16);
    }
}
