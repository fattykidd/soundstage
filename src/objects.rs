//! Where a Dolby Atmos track's sound objects are, a few seconds at a time.
//!
//! Metadata only: no sound is decoded. The track's bytes come out of the file
//! (`mkv.rs`); the open `truehd` parser (truehdd, Apache-2.0) splits them into
//! access units and reads each one's object audio metadata (OAMD, Evolution
//! payload 11). Dolby Digital Plus (JOC) carries the same OAMD in EMDF
//! containers inside its frames (ETSI TS 102 366 Annex H).
//!
//! The approach and much of this code come from Skrin
//! (https://github.com/basswaves/skrin, `src-tauri/src/sound_objects.rs`, MIT,
//! (c) 2026 Basswaves). See NOTICE.md.

use serde::Serialize;
use truehd::process::extract::Extractor;
use truehd::process::parse::Parser;
use truehd::structs::evolution::EvoPayload;
use truehd::structs::oamd::{GAIN_MINUS_INFINITY, ObjectAudioMetadataPayload, SpeakerLabels};
use truehd::utils::bitstream_io::BsIoSliceReader;

use crate::mkv::Mkv;

/// One TrueHD access unit is 1/1200 s at 48 kHz.
const ACCESS_UNIT: f64 = 1.0 / 1200.0;
/// OAMD's sample offsets count at 48 kHz.
const OAMD_RATE: f64 = 48_000.0;
/// The Evolution payload that carries OAMD.
const OAMD_PAYLOAD: u32 = 11;
/// EMDF's sync word, which opens a container in a Dolby Digital Plus frame.
const EMDF_SYNC: u32 = 0x5838;

/// The track formats whose objects can be read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Codec {
    TrueHd,
    /// Dolby Digital Plus; its objects (JOC) are described in EMDF.
    Eac3,
}

impl Codec {
    /// From Matroska's codec ID.
    pub fn of(codec_id: &str) -> Option<Codec> {
        match codec_id {
            "A_TRUEHD" => Some(Codec::TrueHd),
            "A_EAC3" => Some(Codec::Eac3),
            _ => None,
        }
    }
}

/// A stretch of a track's objects.
#[derive(Debug, Serialize, Default)]
pub struct ObjectWindow {
    /// The seconds read, in the file's own time.
    pub from: f64,
    pub to: f64,
    /// Objects that move (the bed's channels aren't among them).
    pub objects: usize,
    /// The bed's channels, by name and place in the room.
    pub bed_channels: Vec<BedChannel>,
    /// Each moment new positions arrived, in time order.
    pub moments: Vec<Moment>,
}

#[derive(Debug, Serialize, PartialEq, Clone)]
pub struct BedChannel {
    pub name: String,
    /// x (-1 left … 1 right), y (-1 back … 1 front), z (0 ear height … 1 ceiling).
    pub at: [f32; 3],
}

#[derive(Debug, Serialize, PartialEq)]
pub struct Moment {
    pub t: f64,
    /// Per moving object: x, y, z as for `BedChannel::at`, and gain in dB;
    /// `None` while it's silent.
    pub p: Vec<Option<[f32; 4]>>,
    /// Per bed channel: sounding now.
    pub b: Vec<bool>,
}

/// Reads `from..to` seconds of a track (its Matroska track number).
pub fn read_window(
    mkv: &mut Mkv,
    track: u64,
    codec: Codec,
    from: f64,
    to: f64,
) -> std::io::Result<ObjectWindow> {
    let mut out = match codec {
        Codec::TrueHd => read_truehd(mkv, track, from, to)?,
        Codec::Eac3 => read_eac3(mkv, track, from, to)?,
    };
    out.moments.retain(|m| m.t >= from && m.t < to);
    out.moments.sort_by(|a, b| a.t.total_cmp(&b.t));
    Ok(out)
}

/// One bed channel's name and place, from the speaker labels OAMD counts in.
fn bed_channel(index: usize) -> Option<BedChannel> {
    let label = SpeakerLabels::from_u8(u8::try_from(index).ok()?)?;
    let [x, y, z] = *label.pos();
    let name = match format!("{label:?}").as_str() {
        "Lss" => "Ls".to_string(),
        "Rss" => "Rs".to_string(),
        other => other.to_string(),
    };
    // The LFE sits below the floor in OAMD's table: put it on the floor, a
    // little in from the front corner, so it can be seen.
    let at = if z < 0.0 {
        [x * 0.85, y * 0.85, 0.0]
    } else {
        [x, y, z]
    };
    Some(BedChannel { name, at })
}

/// The bed's channels and, per channel, whether it sounds in this payload.
fn beds_of(oamd: &ObjectAudioMetadataPayload) -> (Vec<BedChannel>, Vec<bool>) {
    let assignment = &oamd.program_assignment;
    let data = oamd.object_element.as_ref().map(|e| &e.object_data);
    let sounding = |k: usize| {
        data.and_then(|d| d.get(k))
            .and_then(|blocks| blocks.last())
            .is_some_and(|b| {
                !b.b_object_not_active && b.object_basic_info.object_gain != GAIN_MINUS_INFINITY
            })
    };
    let per_object = assignment.bed_assignment.len() == assignment.num_bed_objects;
    let flat: Vec<usize> = assignment
        .bed_assignment
        .iter()
        .flat_map(|a| a.to_index_vec())
        .collect();
    let any = (0..assignment.num_bed_objects).any(sounding);
    let mut channels = Vec::new();
    let mut on = Vec::new();
    for (k, bed) in assignment.bed_assignment.iter().enumerate() {
        for index in bed.to_index_vec() {
            let Some(channel) = bed_channel(index) else {
                continue;
            };
            // One assignment per bed object: its own gain. One for all, with as
            // many channels as bed objects: each its own. Otherwise any.
            let sounds = if per_object {
                sounding(k)
            } else if flat.len() == assignment.num_bed_objects {
                sounding(channels.len())
            } else {
                any
            };
            channels.push(channel);
            on.push(sounds);
        }
    }
    (channels, on)
}

/// The moving objects in one OAMD payload, where its last block leaves them.
fn positions(oamd: &ObjectAudioMetadataPayload) -> Vec<Option<[f32; 4]>> {
    let beds = oamd
        .program_assignment
        .beds_or_isf_count()
        .min(oamd.object_count);
    let pos = oamd.get_damf_pos();
    let data = oamd.object_element.as_ref().map(|e| &e.object_data);
    (beds..oamd.object_count)
        .map(|i| {
            let block = data.and_then(|d| d.get(i)).and_then(|b| b.last())?;
            let gain = block.object_basic_info.object_gain;
            if block.b_object_not_active || gain == GAIN_MINUS_INFINITY {
                return None;
            }
            let [x, y, z] = *pos.get(i)?.last()?;
            Some([x as f32, y as f32, z as f32, gain as f32])
        })
        .collect()
}

/// One OAMD payload as a moment of the window, at `t` plus its offsets.
fn add_moment(out: &mut ObjectWindow, t: f64, sample_offset: Option<u32>, bytes: &[u8]) {
    let Ok(oamd) = ObjectAudioMetadataPayload::read(bytes) else {
        return;
    };
    let offset = sample_offset.unwrap_or(0) as f64
        + oamd
            .object_element
            .as_ref()
            .map_or(0, |e| e.md_update_info.sample_offset) as f64;
    let p = positions(&oamd);
    let (channels, b) = beds_of(&oamd);
    out.objects = out.objects.max(p.len());
    if channels.len() >= out.bed_channels.len() {
        out.bed_channels = channels;
    }
    out.moments.push(Moment {
        t: t + offset / OAMD_RATE,
        p,
        b,
    });
}

fn read_truehd(mkv: &mut Mkv, track: u64, from: f64, to: f64) -> std::io::Result<ObjectWindow> {
    let mut extractor = Extractor::default();
    let mut parser = Parser::default();
    let mut out = ObjectWindow {
        from,
        to,
        ..Default::default()
    };
    // Where each block's bytes start in the pushed stream, and its time.
    let mut starts: Vec<(u64, f64)> = Vec::new();
    let mut pushed = 0u64;
    let mut last_block = usize::MAX;
    let mut in_block = 0u32;

    mkv.blocks(track, from, to, |t, bytes| {
        starts.push((pushed, t));
        pushed += bytes.len() as u64;
        extractor.push_bytes(bytes);
        // Frames before the first major sync can't be read: they're skipped.
        for frame in extractor.by_ref().flatten() {
            let i = starts
                .partition_point(|s| s.0 <= frame.offset)
                .saturating_sub(1);
            if i != last_block {
                last_block = i;
                in_block = 0;
            }
            let t = starts.get(i).map_or(from, |s| s.1) + in_block as f64 * ACCESS_UNIT;
            in_block += 1;
            let Some(unit) = parser.parse_recovering(&frame) else {
                continue;
            };
            let Some(evo) = unit.extra_data.as_ref().and_then(|e| e.evo_frame.as_ref()) else {
                continue;
            };
            for payload in evo
                .evo_payloads
                .iter()
                .filter(|p| p.evo_payload_id == OAMD_PAYLOAD)
            {
                add_moment(
                    &mut out,
                    t,
                    payload.evo_payload_config.smploffst,
                    &payload.evo_payload_byte,
                );
            }
        }
    })?;
    Ok(out)
}

// ---- Dolby Digital Plus ---------------------------------------------------------

/// The E-AC-3 frames in a block, each with how many samples it holds and
/// whether it starts a new stretch of time (the first independent substream).
fn eac3_frames(block: &[u8]) -> Vec<(&[u8], u32, bool)> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(h) = block.get(at..at + 6) {
        if h[0] != 0x0B || h[1] != 0x77 || (h[5] >> 3) <= 10 {
            break;
        }
        let stream_type = h[2] >> 6;
        let substream = (h[2] >> 3) & 7;
        let size = ((((h[2] & 7) as usize) << 8) | h[3] as usize) * 2 + 2;
        let fscod = h[4] >> 6;
        let blocks = if fscod == 3 {
            6
        } else {
            [1, 2, 3, 6][((h[4] >> 4) & 3) as usize]
        };
        let Some(frame) = block.get(at..at + size) else {
            break;
        };
        out.push((frame, blocks * 256, stream_type != 1 && substream == 0));
        at += size;
    }
    if out.is_empty() {
        out.push((block, 1536, true));
    }
    out
}

/// 16 bits from any bit position.
fn bits16(b: &[u8], bit: usize) -> Option<u32> {
    let i = bit / 8;
    let w = ((*b.get(i)? as u32) << 16)
        | ((*b.get(i + 1)? as u32) << 8)
        | *b.get(i + 2).unwrap_or(&0) as u32;
    Some((w >> (8 - bit % 8)) & 0xFFFF)
}

/// The OAMD payloads in a frame's EMDF containers: (sample offset, bytes). A
/// sync word that turns up inside the sound data is told apart by its
/// container not reading through to its end within the length it gave.
fn emdf_oamd(frame: &[u8]) -> Vec<(Option<u32>, Vec<u8>)> {
    let mut out = Vec::new();
    let total = frame.len() * 8;
    let mut bit = 0;
    while bit + 32 <= total {
        if bits16(frame, bit) != Some(EMDF_SYNC) {
            bit += 1;
            continue;
        }
        let Some(len) = bits16(frame, bit + 16) else {
            break;
        };
        let start = bit + 32;
        let end = start + len as usize * 8;
        if len == 0 || end > total {
            bit += 1;
            continue;
        }
        match emdf_container(&frame[start / 8..], start % 8, end - start) {
            Some(found) => {
                out.extend(found);
                bit = end;
            }
            None => bit += 1,
        }
    }
    out
}

fn emdf_container(
    bytes: &[u8],
    skip: usize,
    length_bits: usize,
) -> Option<Vec<(Option<u32>, Vec<u8>)>> {
    let r = &mut BsIoSliceReader::from_slice(bytes);
    r.skip_n(skip as u32).ok()?;
    let version = r.get_n::<u32>(2).ok()?;
    if version == 3 {
        r.get_variable_bits_max(2, 8).ok()?;
    }
    let key_id = r.get_n::<u32>(3).ok()?;
    if key_id == 7 {
        r.get_variable_bits_max(3, 8).ok()?;
    }
    let mut found = Vec::new();
    loop {
        let payload = EvoPayload::read(r).ok()?;
        // An extended ID (31) is a payload this can't step over.
        if payload.evo_payload_id == 31 || r.position().ok()? as usize > skip + length_bits {
            return None;
        }
        if payload.evo_payload_id == 0 {
            return Some(found);
        }
        if payload.evo_payload_id == OAMD_PAYLOAD {
            found.push((
                payload.evo_payload_config.smploffst,
                payload.evo_payload_byte,
            ));
        }
    }
}

fn read_eac3(mkv: &mut Mkv, track: u64, from: f64, to: f64) -> std::io::Result<ObjectWindow> {
    let mut out = ObjectWindow {
        from,
        to,
        ..Default::default()
    };
    mkv.blocks(track, from, to, |t, bytes| {
        let mut samples = 0u32;
        for (frame, n, starts) in eac3_frames(bytes) {
            let at = t + samples as f64 / OAMD_RATE;
            for (offset, oamd) in emdf_oamd(frame) {
                add_moment(&mut out, at, offset, &oamd);
            }
            if starts {
                samples += n;
            }
        }
    })?;
    Ok(out)
}
