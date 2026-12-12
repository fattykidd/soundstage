# Changelog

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
