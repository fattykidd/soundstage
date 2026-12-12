//! DTS:X: its heights and objects, and every channel's level, a few seconds
//! at a time.
//!
//! DTS:X rides in DTS-HD Master Audio's lossless extension: its extra
//! waveforms (the four heights, and in the IMAX Enhanced profiles a few
//! objects) and the objects' positions only come out of the lossless decode.
//! That decode is harletty's `dca` crate (LGPL-2.1-or-later, a Rust port of
//! FFmpeg's DTS decoder; `vendor/dca`). The sound is only measured, never
//! played or written.
//!
//! The approach, and much of this code, come from Skrin
//! (https://github.com/basswaves/skrin, `src-tauri/src/dts_audio.rs`, MIT,
//! (c) 2026 Basswaves). See NOTICE.md.

use dca::{
    ExssKind, HdDecoder, SYNCWORD_CORE_BE, SYNCWORD_SUBSTREAM, SourceRole, SpatialChannel,
    XMetadata, XPresentation, exss_kind, exss_substream_size, parse_header,
};

use crate::levels::{LEVELS_PER_SECOND, LevelWindow, Speaker};
use crate::mkv::Mkv;
use crate::objects::{Moment, ObjectWindow};

const CORE_SYNC: [u8; 4] = SYNCWORD_CORE_BE.to_be_bytes();
const SUBSTREAM_SYNC: [u8; 4] = SYNCWORD_SUBSTREAM.to_be_bytes();
/// The quietest level reported, as in `levels.rs`.
const FLOOR_DB: f32 = -90.0;
/// An object quieter than this counts as silent, and isn't drawn.
const SILENT_DB: f32 = -60.0;

/// What a stretch of a DTS track holds.
pub struct DtsWindow {
    pub levels: LevelWindow,
    /// Its objects, when it's DTS:X with objects.
    pub objects: Option<ObjectWindow>,
    /// "DTS:X 7.1.4 (DTS-HD MA)"; `None` when it isn't DTS:X.
    pub format: Option<String>,
    /// Its layout carries objects (the IMAX Enhanced profiles), not only heights.
    pub has_objects: bool,
    /// The layout rests on harletty's testing against a set of discs, not on a
    /// published specification (the IMAX Enhanced profiles).
    pub experimental: bool,
}

/// Reads `from..from+seconds` of a DTS track (its Matroska track number).
pub fn read_window(
    mkv: &mut Mkv,
    track: u64,
    from: f64,
    seconds: f64,
) -> std::io::Result<DtsWindow> {
    let to = from + seconds;
    let mut reader = Reader::new(from, to);
    let mut split = Splitter::new();
    mkv.blocks(track, from, to, |t, bytes| {
        split.push(t, bytes);
        split.drain(false, &mut |t, core, exss| reader.frame(t, core, exss));
    })?;
    split.drain(true, &mut |t, core, exss| reader.frame(t, core, exss));
    Ok(reader.finish())
}

/// A DCA speaker (FFmpeg's `DCA_SPEAKER_*` numbering) in the room.
fn dca_speaker(index: usize) -> Option<Speaker> {
    let (name, at) = match index {
        0 => ("C", [0.0, 1.0, 0.0]),
        1 => ("L", [-1.0, 1.0, 0.0]),
        2 => ("R", [1.0, 1.0, 0.0]),
        3 | 9 => ("Ls", [-1.0, 0.0, 0.0]),
        4 | 10 => ("Rs", [1.0, 0.0, 0.0]),
        5 => ("LFE", [-0.5, 0.88, 0.0]),
        6 => ("Cb", [0.0, -1.0, 0.0]),
        7 => ("Lb", [-0.6, -1.0, 0.0]),
        8 => ("Rb", [0.6, -1.0, 0.0]),
        11 => ("Lc", [-0.5, 1.0, 0.0]),
        12 => ("Rc", [0.5, 1.0, 0.0]),
        13 => ("Lh", [-0.9, 1.0, 0.75]),
        14 => ("Ch", [0.0, 1.0, 0.75]),
        15 => ("Rh", [0.9, 1.0, 0.75]),
        16 => ("LFE2", [0.5, 0.88, 0.0]),
        17 => ("Lw", [-1.0, 0.5, 0.0]),
        18 => ("Rw", [1.0, 0.5, 0.0]),
        19 => ("Top", [0.0, 0.0, 1.0]),
        20 => ("Ltm", [-0.6, 0.0, 1.0]),
        21 => ("Rtm", [0.6, 0.0, 1.0]),
        22 => ("Ctr", [0.0, -0.45, 1.0]),
        23 => ("Ltr", [-0.6, -0.45, 1.0]),
        24 => ("Rtr", [0.6, -0.45, 1.0]),
        _ => return None,
    };
    Some(Speaker { name, at })
}

/// A DTS:X fixed height channel in the room.
fn height_speaker(channel: SpatialChannel) -> Speaker {
    let (name, at) = match channel {
        SpatialChannel::TopFrontLeft => ("Ltf", [-0.6, 0.45, 1.0]),
        SpatialChannel::TopFrontRight => ("Rtf", [0.6, 0.45, 1.0]),
        SpatialChannel::TopFrontCenter => ("Ctf", [0.0, 0.45, 1.0]),
        SpatialChannel::TopSideLeft => ("Ltm", [-0.6, 0.0, 1.0]),
        SpatialChannel::TopSideRight => ("Rtm", [0.6, 0.0, 1.0]),
        SpatialChannel::TopBackLeft => ("Ltr", [-0.6, -0.45, 1.0]),
        SpatialChannel::TopBackRight => ("Rtr", [0.6, -0.45, 1.0]),
        SpatialChannel::WideLeft => ("Lw", [-1.0, 0.5, 0.0]),
        SpatialChannel::WideRight => ("Rw", [1.0, 0.5, 0.0]),
    };
    Speaker { name, at }
}

/// A DTS:X object's stated direction, in the room's box: the direction kept,
/// pushed out towards the walls as a room's speakers stand, height from its
/// elevation. (Skrin's `room_place`.)
fn room_place(position: dca::SphericalPosition) -> [f32; 3] {
    let [x, y, z] = position.to_adm_cartesian();
    let distance = position.distance().clamp(0.0, 1.0);
    let largest = x.abs().max(y.abs());
    let (x, y) = if largest > 1e-6 {
        (x / largest * distance, y / largest * distance)
    } else {
        (0.0, 0.0)
    };
    let up = if distance > 1e-6 {
        (z / distance).clamp(0.0, 1.0)
    } else {
        0.0
    };
    [x as f32, y as f32, up as f32]
}

fn level_db(sum_squares: f64, count: usize) -> f32 {
    if count == 0 || sum_squares <= 0.0 {
        return FLOOR_DB;
    }
    ((10.0 * (sum_squares / count as f64).log10()) as f32).max(FLOOR_DB)
}

/// One 1/LEVELS_PER_SECOND stretch being added up.
#[derive(Default, Clone)]
struct Bin {
    samples: usize,
    /// Per speaker, the sum of squares.
    speakers: Vec<f64>,
    /// Per object, the sum of squares and its last stated place.
    objects: Vec<(f64, Option<[f32; 3]>)>,
}

struct Reader {
    from: f64,
    to: f64,
    hd: HdDecoder,
    speakers: Vec<Speaker>,
    /// The speaker each DCA speaker index and each height feed is drawn as.
    speaker_of_dca: Vec<Option<usize>>,
    speaker_of_height: Vec<Option<usize>>,
    bins: Vec<Bin>,
    presentation: Option<XPresentation>,
    lossless: bool,
}

impl Reader {
    fn new(from: f64, to: f64) -> Reader {
        let count = ((to - from) * f64::from(LEVELS_PER_SECOND)).ceil() as usize;
        Reader {
            from,
            to,
            hd: HdDecoder::new(),
            speakers: Vec::new(),
            speaker_of_dca: vec![None; 32],
            speaker_of_height: vec![None; 9],
            bins: vec![Bin::default(); count],
            presentation: None,
            lossless: false,
        }
    }

    /// The index of a speaker, added the first time it's seen. Two sources in
    /// the same place (a 5.1 carrier's Ls and Lss) are one speaker.
    fn speaker_index(&mut self, speaker: Speaker) -> usize {
        match self.speakers.iter().position(|s| s.name == speaker.name) {
            Some(i) => i,
            None => {
                self.speakers.push(speaker);
                self.speakers.len() - 1
            }
        }
    }

    fn dca_index(&mut self, index: usize) -> Option<usize> {
        if let Some(i) = self.speaker_of_dca.get(index).copied().flatten() {
            return Some(i);
        }
        let i = self.speaker_index(dca_speaker(index)?);
        self.speaker_of_dca[index] = Some(i);
        Some(i)
    }

    fn height_index(&mut self, channel: SpatialChannel) -> usize {
        let k = channel as usize;
        if let Some(i) = self.speaker_of_height.get(k).copied().flatten() {
            return i;
        }
        let i = self.speaker_index(height_speaker(channel));
        if let Some(slot) = self.speaker_of_height.get_mut(k) {
            *slot = Some(i);
        }
        i
    }

    /// One frame (its core, and its extension substream if any) at `t`.
    /// Returns its length in seconds.
    fn frame(&mut self, t: f64, core: &[u8], exss: Option<&[u8]>) -> Option<f64> {
        let info = parse_header(core).ok()?;
        let seconds = info.samples_per_channel() as f64 / f64::from(info.sample_rate.max(1));
        // A core-only frame carries no extension to measure.
        let Some(exss) = exss else {
            return Some(seconds);
        };
        let Ok(frame) = self.hd.decode(core, exss) else {
            return Some(seconds);
        };
        self.lossless |= frame.lossless;
        let rate = f64::from(frame.sample_rate.max(1));
        let count = frame.bed_sample_count();
        // Frames before the window (the reading starts at the cluster before
        // it) prime the decoder but aren't measured.
        if count == 0 || t < self.from || t >= self.to {
            return Some(count as f64 / rate);
        }
        let bin = ((t - self.from) * f64::from(LEVELS_PER_SECOND)) as usize;
        if bin >= self.bins.len() {
            return Some(count as f64 / rate);
        }
        let presentation = XPresentation::detect(&frame);
        if presentation.is_some() {
            self.presentation = presentation;
        }
        let metadata =
            presentation.and_then(|p| XMetadata::parse(&frame.x_payload, p.feed_count()).ok());
        let energy = |samples: &[f32]| {
            samples
                .iter()
                .map(|&v| f64::from(v) * f64::from(v))
                .sum::<f64>()
        };

        // The bed.
        let mut sums: Vec<(usize, f64)> = Vec::new();
        for (index, channel) in frame.samples.iter().enumerate() {
            let Some(channel) = channel else { continue };
            if let Some(speaker) = self.dca_index(index) {
                sums.push((speaker, energy(channel)));
            }
        }
        // DTS:X: the fixed heights join the bed; the objects are objects.
        let mut objects: Vec<(f64, Option<[f32; 3]>)> = Vec::new();
        if let Some(p) = presentation {
            for (feed, &channel) in p.fixed_feeds().zip(p.fixed_channels()) {
                let speaker = self.height_index(channel);
                if let Some(samples) = frame.x_samples.get(feed) {
                    sums.push((speaker, energy(samples)));
                }
            }
            for feed in p.object_feeds() {
                let level = frame.x_samples.get(feed).map_or(0.0, |s| energy(s));
                let place = match metadata
                    .as_ref()
                    .and_then(|m| m.source(feed))
                    .map(|s| s.role)
                {
                    Some(SourceRole::Object { position, .. }) => Some(room_place(position)),
                    _ => None,
                };
                objects.push((level, place));
            }
        }

        let bin = &mut self.bins[bin];
        bin.samples += count;
        for (speaker, sum) in sums {
            if bin.speakers.len() <= speaker {
                bin.speakers.resize(speaker + 1, 0.0);
            }
            bin.speakers[speaker] += sum;
        }
        if bin.objects.len() < objects.len() {
            bin.objects.resize(objects.len(), (0.0, None));
        }
        for (k, (sum, place)) in objects.into_iter().enumerate() {
            bin.objects[k].0 += sum;
            if place.is_some() {
                bin.objects[k].1 = place;
            }
        }
        Some(count as f64 / rate)
    }

    fn finish(self) -> DtsWindow {
        let speakers = self.speakers.len();
        let levels = self
            .bins
            .iter()
            .map(|bin| {
                (0..speakers)
                    .map(|i| level_db(bin.speakers.get(i).copied().unwrap_or(0.0), bin.samples))
                    .collect()
            })
            .collect();
        let carrier = if self.lossless { "DTS-HD MA" } else { "DTS-HD" };
        let format = self
            .presentation
            .map(|p| format!("DTS:X {} ({carrier})", p.layout_label()));
        let experimental = self.presentation.is_some_and(|p| p.is_experimental());
        let has_objects = self
            .presentation
            .is_some_and(|p| !p.object_feeds().is_empty());

        let object_count = self.bins.iter().map(|b| b.objects.len()).max().unwrap_or(0);
        let objects = (object_count > 0).then(|| {
            let mut last: Vec<Option<[f32; 3]>> = vec![None; object_count];
            let moments = self
                .bins
                .iter()
                .enumerate()
                .filter(|(_, bin)| bin.samples > 0)
                .map(|(i, bin)| {
                    let p = (0..object_count)
                        .map(|k| {
                            let (sum, place) = bin.objects.get(k).copied().unwrap_or((0.0, None));
                            if place.is_some() {
                                last[k] = place;
                            }
                            let db = level_db(sum, bin.samples);
                            match last[k] {
                                Some([x, y, z]) if db > SILENT_DB => Some([x, y, z, db]),
                                _ => None,
                            }
                        })
                        .collect();
                    Moment {
                        t: self.from + i as f64 / f64::from(LEVELS_PER_SECOND),
                        p,
                        b: Vec::new(),
                    }
                })
                .collect();
            ObjectWindow {
                from: self.from,
                to: self.to,
                objects: object_count,
                bed_channels: Vec::new(),
                moments,
            }
        });

        DtsWindow {
            levels: LevelWindow {
                from: self.from,
                to: self.to,
                rate: LEVELS_PER_SECOND,
                speakers: self.speakers,
                levels,
            },
            objects,
            format,
            has_objects,
            experimental,
        }
    }
}

/// What the splitter hands each frame to: its time, core and extension
/// substream. It answers the frame's length in seconds.
type FrameSink<'a> = dyn FnMut(f64, &[u8], Option<&[u8]>) -> Option<f64> + 'a;

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Splits a track's bytes into DTS frames (a core, then its extension
/// substream where there is one), keeping each frame's time: the time of the
/// block it began in, plus the frames since. (Skrin's `Splitter`.)
struct Splitter {
    buf: Vec<u8>,
    /// Bytes dropped from the front of `buf` so far.
    dropped: usize,
    /// (absolute byte offset, block time), in order.
    marks: std::collections::VecDeque<(usize, f64)>,
    /// The mark the last frame was timed from, and the seconds since it.
    since: Option<(usize, f64)>,
}

impl Splitter {
    fn new() -> Splitter {
        Splitter {
            buf: Vec::new(),
            dropped: 0,
            marks: Default::default(),
            since: None,
        }
    }

    fn push(&mut self, t: f64, bytes: &[u8]) {
        self.marks.push_back((self.dropped + self.buf.len(), t));
        self.buf.extend_from_slice(bytes);
    }

    /// The time of a frame starting at absolute offset `at`.
    fn time_at(&mut self, at: usize) -> Option<f64> {
        while self.marks.len() > 1 && self.marks[1].0 <= at {
            self.marks.pop_front();
        }
        let &(mark, t) = self.marks.front()?;
        let elapsed = match self.since {
            Some((m, s)) if m == mark => s,
            _ => 0.0,
        };
        self.since = Some((mark, elapsed));
        Some(t + elapsed)
    }

    fn advance(&mut self, seconds: f64) {
        if let Some((_, s)) = self.since.as_mut() {
            *s += seconds;
        }
    }

    /// Every complete frame now in the buffer, to `each(time, core, exss)`.
    fn drain(&mut self, at_end: bool, each: &mut FrameSink) {
        let mut consumed = 0usize;
        loop {
            let rest = &self.buf[consumed..];
            let Some(sync) = find(rest, &CORE_SYNC) else {
                consumed += rest.len().saturating_sub(CORE_SYNC.len() - 1);
                break;
            };
            consumed += sync;
            let rest = &self.buf[consumed..];
            let info = match parse_header(rest) {
                Ok(info) => info,
                Err(dca::HeaderParseError::InsufficientData) => break,
                Err(_) => {
                    consumed += CORE_SYNC.len();
                    continue;
                }
            };
            let core_size = info.frame_size;
            let testable = rest.len() >= core_size + SUBSTREAM_SYNC.len();
            if !testable && !(at_end && rest.len() >= core_size) {
                break;
            }
            let mut size = core_size;
            let mut exss: Option<(usize, usize)> = None;
            if testable && rest[core_size..core_size + 4] == SUBSTREAM_SYNC {
                match exss_substream_size(&rest[core_size..])
                    .filter(|&e| rest.len() >= core_size + e)
                {
                    Some(e) => {
                        size = core_size + e;
                        if exss_kind(&rest[core_size..core_size + e]) != ExssKind::Core {
                            exss = Some((core_size, e));
                        }
                    }
                    None if at_end => {}
                    None => break,
                }
            }
            let start = self.dropped + consumed;
            let time = self.time_at(start);
            let rest = &self.buf[consumed..];
            let core = &rest[..core_size];
            let ext = exss.map(|(o, e)| &rest[o..o + e]);
            if let Some(t) = time
                && let Some(s) = each(t, core, ext)
            {
                self.advance(s);
            }
            consumed += size;
        }
        self.buf.drain(..consumed);
        self.dropped += consumed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real DTS:X file, named by `SOUNDSTAGE_DTSX_SAMPLE`: run with --ignored.
    #[test]
    #[ignore]
    fn reads_a_real_dtsx_sample() {
        let path = std::env::var("SOUNDSTAGE_DTSX_SAMPLE").expect("SOUNDSTAGE_DTSX_SAMPLE");
        let mut mkv = Mkv::open(std::path::Path::new(&path)).unwrap();
        let track = mkv
            .tracks
            .iter()
            .find(|t| t.codec == "A_DTS")
            .unwrap()
            .number;
        let window = read_window(&mut mkv, track, 0.0, 20.0).unwrap();
        eprintln!("{:?} experimental {}", window.format, window.experimental);
        assert!(window.format.is_some());
        if let Some(objects) = &window.objects {
            let sounding = objects
                .moments
                .iter()
                .filter(|m| m.p.iter().any(Option::is_some))
                .count();
            eprintln!(
                "{} objects, sounding in {sounding} of {} moments",
                objects.objects,
                objects.moments.len()
            );
        }
    }
}
