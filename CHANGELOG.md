# Changelog

## 0.5.1
- Jellyfin on Windows, Soundstage in Docker: `SOUNDSTAGE_PATH_MAP` maps Windows paths
  (`D:\=/mnt/d/`) into the container, and the README shows a Docker Desktop setup. Thanks to
  [@andysub](https://github.com/andysub) for this
  ([#1](https://github.com/fattykidd/soundstage/pull/1)).
- Only Windows prefixes have their `\` turned into `/`, so a Linux mapping keeps a file name
  with a backslash in it as it is; and the README's example quotes the map, which Soundstage's
  own settings reader needs.

## 0.5.0
- A layout for Unfolded Circle remotes' web views (firmware 2.14 and later): add
  `?remote` to the address. The room fills the remote's tall screen, seen from higher
  up; OK or a tap switches to big meters; left and right nudge the sync. It draws at
  most 30 frames a second with shorter trails, and catches up with the film as soon as
  the remote's display comes back on. As a small activity widget it shows just the room.
- The room fits between the words above and below it as they're laid out, rather than
  fixed margins.

## 0.4.1
- The page's clock jumped back and forth by several seconds on a real server, blanking the
  view at each jump: Jellyfin's check-in time isn't always the time of the report just seen.
  A check-in older than the last poll is no longer trusted (the middle of the poll is used
  instead), so the position stays within a few tenths of a second whichever way the check-in
  time is off, and exact when it's right.
- A jump of the page's clock (now only for gaps over 1.5 seconds) keeps the sound already
  fetched where it still covers the new position, so the view doesn't go blank.

## 0.4.0
- Runs without Docker, on Linux (x86-64 and ARM), Windows and macOS: each
  release has a download for each, and the README says how to set it up and
  start it with the machine.
- Settings can come from a `soundstage.env` file next to the program (or in the
  folder it's started from), as well as the environment.
- ffmpeg and ffprobe are found on the PATH or in Jellyfin's own folder, and the
  first lines of the log say which were found. `FFMPEG` and `FFPROBE` set them.
- HTTPS to Jellyfin goes through rustls with ring, which builds the same on
  every system.
- Players can ask about the track they're playing directly
  (`/api/track` and `/api/window` with `item`, `source` and `stream`), whatever
  session the page follows. JellyELEC's Sound view does.

## 0.3.0
- Timing is counted from when the player made each report (Jellyfin's
  `LastPlaybackCheckIn`), not from when Soundstage next asked: tested against a
  player reporting every 10 seconds, it stays within a millisecond or two of
  the true position, from the first second of a film. It used to lag by up to
  a second, more at the start of a film.
- The page closes small drifts gently, so objects never jump, and jumps only
  on a seek or pause.
- A Sync control on the page (and `SOUNDSTAGE_OFFSET_MS` for its starting
  value) moves the view later to match what's heard through the receiver,
  which takes a moment to process the sound. Each browser keeps its own.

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
