//! One sound track's bytes out of a Matroska file, from a point in the film,
//! for reading its Atmos objects (`objects.rs`).
//!
//! Taken from Skrin (https://github.com/basswaves/skrin, `src-tauri/src/mkv_audio.rs`,
//! MIT, (c) 2026 Basswaves), with its file type swapped for `std::fs::File` and the
//! parts Soundstage doesn't use left out. See NOTICE.md.
//!
//! Small and our own on purpose: the `matroska-demuxer` crate's seek failed on
//! real library files (notes: OBJECT-AUDIO.md, 2026-11-28). This reads only
//! what it needs — the track list, the time scale, the Cues if there are any —
//! then jumps to the cluster at or before the asked time and copies one
//! track's blocks, skipping every other track's without reading them.
//!
//! Field IDs from the Matroska specification (RFC 9559). A file without Cues
//! is found by halving: jump to a byte share, find the next cluster, read its
//! timestamp, until the cluster before the time is found.

use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

const EBML: u32 = 0x1A45_DFA3;
const SEGMENT: u32 = 0x1853_8067;
const SEEK_HEAD: u32 = 0x114D_9B74;
const SEEK: u32 = 0x4DBB;
const SEEK_ID: u32 = 0x53AB;
const SEEK_POSITION: u32 = 0x53AC;
const INFO: u32 = 0x1549_A966;
const TIMESTAMP_SCALE: u32 = 0x2A_D7B1;
const DURATION: u32 = 0x4489;
const TRACKS: u32 = 0x1654_AE6B;
const TRACK_ENTRY: u32 = 0xAE;
const TRACK_NUMBER: u32 = 0xD7;
const TRACK_TYPE: u32 = 0x83;
const CODEC_ID: u32 = 0x86;
const AUDIO: u32 = 0xE1;
const CHANNELS: u32 = 0x9F;
const BIT_DEPTH: u32 = 0x6264;
const CUES: u32 = 0x1C53_BB6B;
const CUE_POINT: u32 = 0xBB;
const CUE_TIME: u32 = 0xB3;
const CUE_TRACK_POSITIONS: u32 = 0xB7;
const CUE_CLUSTER_POSITION: u32 = 0xF1;
const CLUSTER: u32 = 0x1F43_B675;
const CLUSTER_TIMESTAMP: u32 = 0xE7;
const SIMPLE_BLOCK: u32 = 0xA3;
const BLOCK_GROUP: u32 = 0xA0;
const BLOCK: u32 = 0xA1;

/// Elements that end a cluster of unknown size when they appear.
const TOP_LEVEL: [u32; 7] = [
    CLUSTER,
    CUES,
    INFO,
    TRACKS,
    SEEK_HEAD,
    0x1941_A469,
    0x1254_C367,
];

/// The size every bit set means "unknown" (a live stream's cluster).
const UNKNOWN: u64 = u64::MAX;

#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    pub number: u64,
    /// 1 video, 2 audio, 17 subtitle.
    pub kind: u64,
    pub codec: String,
    /// The audio element's channels and bit depth (0 where not said): a
    /// PCM track's samples are laid out by them.
    pub channels: u64,
    pub bits: u64,
}

pub struct Mkv {
    r: BufReader<File>,
    len: u64,
    /// Where the segment's data starts: positions in SeekHead and Cues count from here.
    segment: u64,
    segment_end: u64,
    /// Nanoseconds per timestamp unit.
    scale: u64,
    pub duration: Option<f64>,
    pub tracks: Vec<Track>,
    /// (time in seconds, absolute byte offset of the cluster), in order.
    cues: Vec<(f64, u64)>,
    first_cluster: Option<u64>,
}

fn bad(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_string())
}

/// An element ID, its marker bits kept (as the specification writes them).
fn read_id(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b)?;
    let len = b[0].leading_zeros() as usize + 1;
    if len > 4 {
        return Err(bad("not an element ID"));
    }
    let mut id = b[0] as u32;
    for _ in 1..len {
        r.read_exact(&mut b)?;
        id = (id << 8) | b[0] as u32;
    }
    Ok(id)
}

/// A variable-length number with its marker bit taken off; all ones is [`UNKNOWN`].
/// Also says how many bytes it took.
fn read_vint(r: &mut impl Read) -> io::Result<(u64, usize)> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b)?;
    let len = b[0].leading_zeros() as usize + 1;
    if len > 8 {
        return Err(bad("not a size"));
    }
    let mut v = (b[0] as u64) & (0xFF >> len);
    let mut all_ones = v == (0xFF >> len) as u64;
    for _ in 1..len {
        r.read_exact(&mut b)?;
        all_ones &= b[0] == 0xFF;
        v = (v << 8) | b[0] as u64;
    }
    Ok((if all_ones { UNKNOWN } else { v }, len))
}

fn read_uint(r: &mut impl Read, size: u64) -> io::Result<u64> {
    if size > 8 {
        return Err(bad("number too long"));
    }
    let mut v = 0u64;
    let mut b = [0u8; 1];
    for _ in 0..size {
        r.read_exact(&mut b)?;
        v = (v << 8) | b[0] as u64;
    }
    Ok(v)
}

fn read_float(r: &mut impl Read, size: u64) -> io::Result<f64> {
    match size {
        4 => {
            let mut b = [0u8; 4];
            r.read_exact(&mut b)?;
            Ok(f32::from_be_bytes(b) as f64)
        }
        8 => {
            let mut b = [0u8; 8];
            r.read_exact(&mut b)?;
            Ok(f64::from_be_bytes(b))
        }
        _ => Err(bad("float of odd size")),
    }
}

fn read_bytes(r: &mut impl Read, size: u64) -> io::Result<Vec<u8>> {
    if size > 64 << 20 {
        return Err(bad("element too large"));
    }
    let mut v = vec![0u8; size as usize];
    r.read_exact(&mut v)?;
    Ok(v)
}

impl Mkv {
    pub fn open(path: &Path) -> io::Result<Mkv> {
        Self::open_with_buffer(path, 256 << 10)
    }

    /// With a read buffer of `capacity` bytes: small for a reader that takes
    /// a few bytes of each video frame and skips the rest, so
    /// the picture itself is not read along.
    pub fn open_with_buffer(path: &Path, capacity: usize) -> io::Result<Mkv> {
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        let mut m = Mkv {
            r: BufReader::with_capacity(capacity, file),
            len,
            segment: 0,
            segment_end: len,
            scale: 1_000_000,
            duration: None,
            tracks: Vec::new(),
            cues: Vec::new(),
            first_cluster: None,
        };
        m.read_head()?;
        Ok(m)
    }

    fn pos(&mut self) -> io::Result<u64> {
        self.r.stream_position()
    }

    fn skip(&mut self, n: u64) -> io::Result<()> {
        self.r.seek_relative(n as i64)
    }

    fn read_head(&mut self) -> io::Result<()> {
        if read_id(&mut self.r)? != EBML {
            return Err(bad("not a Matroska file"));
        }
        let (size, _) = read_vint(&mut self.r)?;
        self.skip(size)?;
        if read_id(&mut self.r)? != SEGMENT {
            return Err(bad("no segment"));
        }
        let (size, _) = read_vint(&mut self.r)?;
        self.segment = self.pos()?;
        if size != UNKNOWN {
            self.segment_end = (self.segment + size).min(self.len);
        }
        // The top level up to the first cluster; what lies beyond it is found
        // through the SeekHead.
        let mut seek_tracks = None;
        let mut seek_info = None;
        let mut seek_cues = None;
        let mut have_info = false;
        while self.pos()? < self.segment_end {
            let at = self.pos()?;
            let id = read_id(&mut self.r)?;
            let (size, _) = read_vint(&mut self.r)?;
            match id {
                SEEK_HEAD => {
                    for (sid, p) in self.read_seek_head(size)? {
                        let p = self.segment + p;
                        match sid {
                            TRACKS => seek_tracks = Some(p),
                            INFO => seek_info = Some(p),
                            CUES => seek_cues = Some(p),
                            _ => {}
                        }
                    }
                }
                INFO => {
                    self.read_info(size)?;
                    have_info = true;
                }
                TRACKS => self.read_tracks(size)?,
                CUES => self.read_cues(size)?,
                CLUSTER => {
                    self.first_cluster = Some(at);
                    break;
                }
                _ if size == UNKNOWN => return Err(bad("element of unknown size")),
                _ => self.skip(size)?,
            }
        }
        if !have_info && let Some(p) = seek_info {
            self.at_element(p, INFO, |m, size| m.read_info(size))?;
        }
        if self.tracks.is_empty()
            && let Some(p) = seek_tracks
        {
            self.at_element(p, TRACKS, |m, size| m.read_tracks(size))?;
        }
        if self.cues.is_empty()
            && let Some(p) = seek_cues
        {
            // A file with broken Cues is still read, by halving.
            let _ = self.at_element(p, CUES, |m, size| m.read_cues(size));
        }
        if self.tracks.is_empty() {
            return Err(bad("no track list"));
        }
        Ok(())
    }

    fn at_element(
        &mut self,
        at: u64,
        want: u32,
        read: impl FnOnce(&mut Self, u64) -> io::Result<()>,
    ) -> io::Result<()> {
        self.r.seek(SeekFrom::Start(at))?;
        if read_id(&mut self.r)? != want {
            return Err(bad("SeekHead points elsewhere"));
        }
        let (size, _) = read_vint(&mut self.r)?;
        read(self, size)
    }

    /// Children of a master element of this size, each handed to `each` with
    /// its ID and size; `each` must consume exactly that many bytes.
    fn children(
        &mut self,
        size: u64,
        mut each: impl FnMut(&mut Self, u32, u64) -> io::Result<()>,
    ) -> io::Result<()> {
        let end = self.pos()? + size;
        while self.pos()? < end {
            let id = read_id(&mut self.r)?;
            let (s, _) = read_vint(&mut self.r)?;
            if s == UNKNOWN {
                return Err(bad("element of unknown size"));
            }
            each(self, id, s)?;
        }
        Ok(())
    }

    fn read_seek_head(&mut self, size: u64) -> io::Result<Vec<(u32, u64)>> {
        let mut out = Vec::new();
        self.children(size, |m, id, s| {
            if id != SEEK {
                return m.skip(s);
            }
            let (mut sid, mut p) = (0u32, None);
            m.children(s, |m, id, s| match id {
                SEEK_ID => {
                    sid = read_uint(&mut m.r, s)? as u32;
                    Ok(())
                }
                SEEK_POSITION => {
                    p = Some(read_uint(&mut m.r, s)?);
                    Ok(())
                }
                _ => m.skip(s),
            })?;
            if let Some(p) = p {
                out.push((sid, p));
            }
            Ok(())
        })?;
        Ok(out)
    }

    fn read_info(&mut self, size: u64) -> io::Result<()> {
        let mut duration = None;
        self.children(size, |m, id, s| match id {
            TIMESTAMP_SCALE => {
                m.scale = read_uint(&mut m.r, s)?.max(1);
                Ok(())
            }
            DURATION => {
                duration = Some(read_float(&mut m.r, s)?);
                Ok(())
            }
            _ => m.skip(s),
        })?;
        self.duration = duration.map(|d| d * self.scale as f64 / 1e9);
        Ok(())
    }

    fn read_tracks(&mut self, size: u64) -> io::Result<()> {
        let mut tracks = Vec::new();
        self.children(size, |m, id, s| {
            if id != TRACK_ENTRY {
                return m.skip(s);
            }
            let mut t = Track {
                number: 0,
                kind: 0,
                codec: String::new(),
                channels: 0,
                bits: 0,
            };
            m.children(s, |m, id, s| match id {
                TRACK_NUMBER => {
                    t.number = read_uint(&mut m.r, s)?;
                    Ok(())
                }
                TRACK_TYPE => {
                    t.kind = read_uint(&mut m.r, s)?;
                    Ok(())
                }
                CODEC_ID => {
                    t.codec = String::from_utf8_lossy(&read_bytes(&mut m.r, s)?)
                        .trim_end_matches('\0')
                        .to_string();
                    Ok(())
                }
                AUDIO => m.children(s, |m, id, s| match id {
                    CHANNELS => {
                        t.channels = read_uint(&mut m.r, s)?;
                        Ok(())
                    }
                    BIT_DEPTH => {
                        t.bits = read_uint(&mut m.r, s)?;
                        Ok(())
                    }
                    _ => m.skip(s),
                }),
                _ => m.skip(s),
            })?;
            tracks.push(t);
            Ok(())
        })?;
        self.tracks = tracks;
        Ok(())
    }

    fn read_cues(&mut self, size: u64) -> io::Result<()> {
        let mut cues = Vec::new();
        self.children(size, |m, id, s| {
            if id != CUE_POINT {
                return m.skip(s);
            }
            let (mut time, mut at) = (None, None);
            m.children(s, |m, id, s| match id {
                CUE_TIME => {
                    time = Some(read_uint(&mut m.r, s)?);
                    Ok(())
                }
                CUE_TRACK_POSITIONS => m.children(s, |m, id, s| {
                    if id == CUE_CLUSTER_POSITION && at.is_none() {
                        at = Some(read_uint(&mut m.r, s)?);
                        Ok(())
                    } else {
                        m.skip(s)
                    }
                }),
                _ => m.skip(s),
            })?;
            if let (Some(t), Some(p)) = (time, at) {
                cues.push((t as f64 * m.scale as f64 / 1e9, m.segment + p));
            }
            Ok(())
        })?;
        cues.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.cues = cues;
        Ok(())
    }

    /// The next cluster at or after this byte, found by its ID, and its
    /// timestamp in seconds. A false match inside a block is caught by
    /// reading its first child: a cluster starts with its timestamp.
    fn cluster_from(&mut self, from: u64) -> io::Result<Option<(u64, f64)>> {
        let id = CLUSTER.to_be_bytes();
        let mut at = from;
        let mut buf = vec![0u8; 64 << 10];
        while at < self.segment_end {
            self.r.seek(SeekFrom::Start(at))?;
            let n = self.r.read(&mut buf)?;
            if n < 4 {
                return Ok(None);
            }
            if let Some(i) = buf[..n].windows(4).position(|w| w == id) {
                let start = at + i as u64;
                if let Ok(Some(t)) = self.cluster_time(start) {
                    return Ok(Some((start, t)));
                }
                at = start + 1;
            } else {
                at += (n - 3) as u64;
            }
        }
        Ok(None)
    }

    fn cluster_time(&mut self, at: u64) -> io::Result<Option<f64>> {
        self.r.seek(SeekFrom::Start(at))?;
        if read_id(&mut self.r)? != CLUSTER {
            return Ok(None);
        }
        let _ = read_vint(&mut self.r)?;
        if read_id(&mut self.r)? != CLUSTER_TIMESTAMP {
            return Ok(None);
        }
        let (s, _) = read_vint(&mut self.r)?;
        if s == 0 || s > 8 {
            return Ok(None);
        }
        Ok(Some(
            read_uint(&mut self.r, s)? as f64 * self.scale as f64 / 1e9,
        ))
    }

    /// The byte of a cluster that starts at or before `t`.
    fn cluster_before(&mut self, t: f64) -> io::Result<u64> {
        let first = self.first_cluster.unwrap_or(self.segment);
        if !self.cues.is_empty() {
            let i = self.cues.partition_point(|c| c.0 <= t);
            return Ok(if i == 0 { first } else { self.cues[i - 1].1 });
        }
        // Halving over the bytes: keep the last cluster found at or before t.
        let (mut lo, mut hi, mut best) = (first, self.segment_end, first);
        while hi - lo > 1 << 20 {
            let mid = lo + (hi - lo) / 2;
            match self.cluster_from(mid)? {
                Some((at, ct)) if ct <= t => {
                    best = at;
                    lo = at + 1;
                }
                Some((at, _)) => hi = at.min(mid).max(lo + 1),
                None => hi = mid,
            }
        }
        Ok(best)
    }

    /// Hands every block of `track` whose time is in `from..to` seconds, in
    /// file order, to `each` with its time and its frames' bytes (laced
    /// frames one after another). Reads from the cluster before `from`.
    pub fn blocks(
        &mut self,
        track: u64,
        from: f64,
        to: f64,
        mut each: impl FnMut(f64, &[u8]),
    ) -> io::Result<()> {
        self.blocks_with(track, from, to, None, |t, b, _| each(t, b))
    }

    fn blocks_with(
        &mut self,
        track: u64,
        from: f64,
        to: f64,
        tail: Option<(u64, u64)>,
        mut each: impl FnMut(f64, &[u8], &[u8]),
    ) -> io::Result<()> {
        let mut at = self.cluster_before(from)?;
        self.r.seek(SeekFrom::Start(at))?;
        loop {
            if at >= self.segment_end {
                return Ok(());
            }
            let id = match read_id(&mut self.r) {
                Ok(id) => id,
                Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
                Err(e) => return Err(e),
            };
            let (size, _) = read_vint(&mut self.r)?;
            if id != CLUSTER {
                if size == UNKNOWN {
                    return Err(bad("element of unknown size"));
                }
                self.skip(size)?;
                at = self.pos()?;
                continue;
            }
            let start = self.pos()?;
            let end = if size == UNKNOWN {
                self.segment_end
            } else {
                start + size
            };
            let mut cluster_t = 0.0;
            let mut past = false;
            while self.pos()? < end {
                let child_at = self.pos()?;
                let cid = match read_id(&mut self.r) {
                    Ok(id) => id,
                    Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
                    Err(e) => return Err(e),
                };
                if size == UNKNOWN && TOP_LEVEL.contains(&cid) {
                    // The next top-level element: this cluster is over.
                    self.r.seek(SeekFrom::Start(child_at))?;
                    break;
                }
                let (cs, _) = read_vint(&mut self.r)?;
                if cs == UNKNOWN {
                    return Err(bad("element of unknown size"));
                }
                match cid {
                    CLUSTER_TIMESTAMP => {
                        cluster_t = read_uint(&mut self.r, cs)? as f64 * self.scale as f64 / 1e9;
                        if cluster_t >= to {
                            past = true;
                            break;
                        }
                    }
                    SIMPLE_BLOCK => {
                        self.block(cs, track, cluster_t, from, to, tail, &mut each, &mut past)?
                    }
                    BLOCK_GROUP => {
                        let group_end = self.pos()? + cs;
                        while self.pos()? < group_end {
                            let gid = read_id(&mut self.r)?;
                            let (gs, _) = read_vint(&mut self.r)?;
                            if gid == BLOCK {
                                self.block(
                                    gs, track, cluster_t, from, to, tail, &mut each, &mut past,
                                )?;
                            } else {
                                self.skip(gs)?;
                            }
                        }
                    }
                    _ => self.skip(cs)?,
                }
                if past {
                    break;
                }
            }
            if past {
                return Ok(());
            }
            at = self.pos()?.max(if size == UNKNOWN { 0 } else { end });
            self.r.seek(SeekFrom::Start(at))?;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn block(
        &mut self,
        size: u64,
        track: u64,
        cluster_t: f64,
        from: f64,
        to: f64,
        tail: Option<(u64, u64)>,
        each: &mut impl FnMut(f64, &[u8], &[u8]),
        past: &mut bool,
    ) -> io::Result<()> {
        let (number, n) = read_vint(&mut self.r)?;
        let rest = size
            .checked_sub(n as u64)
            .ok_or_else(|| bad("block too short"))?;
        if number != track {
            return self.skip(rest);
        }
        if let Some((first, keep)) = tail {
            let mut head = [0u8; 3];
            if rest < 3 {
                return Err(bad("block too short"));
            }
            self.r.read_exact(&mut head)?;
            let body = rest - 3;
            let t =
                cluster_t + i16::from_be_bytes([head[0], head[1]]) as f64 * self.scale as f64 / 1e9;
            if t >= to {
                *past = true;
                return Ok(());
            }
            if t < from || (head[2] >> 1) & 3 != 0 {
                return self.skip(body);
            }
            let start = read_bytes(&mut self.r, body.min(first))?;
            let left = body - start.len() as u64;
            let take = left.min(keep);
            self.skip(left - take)?;
            let end = read_bytes(&mut self.r, take)?;
            each(t, &start, &end);
            return Ok(());
        }
        let data = read_bytes(&mut self.r, rest)?;
        if data.len() < 3 {
            return Err(bad("block too short"));
        }
        let rel = i16::from_be_bytes([data[0], data[1]]) as f64 * self.scale as f64 / 1e9;
        let t = cluster_t + rel;
        if t >= to {
            *past = true;
            return Ok(());
        }
        if t < from {
            return Ok(());
        }
        let flags = data[2];
        let body = &data[3..];
        let frames = match (flags >> 1) & 3 {
            0 => body,
            lacing => &body[lace_header(body, lacing).ok_or_else(|| bad("bad lacing"))?..],
        };
        each(t, frames, &[]);
        Ok(())
    }
}

/// How many bytes a laced block's header takes (the frames follow it, one
/// after another). 1 Xiph, 2 fixed size, 3 EBML.
fn lace_header(body: &[u8], lacing: u8) -> Option<usize> {
    let count = *body.first()? as usize + 1;
    let mut i = 1;
    match lacing {
        2 => {}
        1 => {
            for _ in 0..count - 1 {
                loop {
                    let b = *body.get(i)?;
                    i += 1;
                    if b != 255 {
                        break;
                    }
                }
            }
        }
        3 => {
            for _ in 0..count - 1 {
                let b = *body.get(i)?;
                let len = b.leading_zeros() as usize + 1;
                if len > 8 {
                    return None;
                }
                i += len;
            }
        }
        _ => return None,
    }
    (i <= body.len()).then_some(i)
}
