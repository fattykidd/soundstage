# Changelog

## 0.2.0
- DTS:X: its four heights lit by their real levels, and the objects of its IMAX
  Enhanced profiles drawn like Atmos's, read from the track's own lossless
  decode with harletty's `dca` (LGPL, in `vendor/dca`). Every channel's level
  comes from the same decode. Layouts worked out from testing rather than a
  specification are marked as such on the page.
- The badges read "DTS:X · 7.1.4+1 · DTS-HD MA", and overhead speakers have a
  faint line down to the floor. The meters are shown front to back, then
  overhead.

## 0.1.2
- The log filled with "drc_start_up_gain too large" warnings while an Atmos
  movie played: the truehd parser noting harmless oddities in the track's
  loudness metadata. Only its errors are logged now (`RUST_LOG` overrides).

## 0.1.1
- Atmos tracks showed as having no objects on the server: Debian 12's ffprobe
  (ffmpeg 5.1) doesn't say "Atmos" in a TrueHD track's profile, and that's what
  Soundstage went by. It now reads a few seconds of the track itself to see
  whether it carries objects, whatever ffprobe says.
- The image is built on Debian 13 (trixie), with ffmpeg 7.

## 0.1.0
- First version: a live room view of what's playing in Jellyfin, with Atmos
  objects (Dolby TrueHD and Dolby Digital Plus) and every speaker lit by its
  level.
