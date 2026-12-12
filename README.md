# Soundstage

A live view of a film's sound, for whatever's playing in Jellyfin.

Open it on a phone, tablet or laptop while a movie plays, and you see the room
from behind your seat:

- **Atmos objects** where the mix puts them, as they move: overhead, beside
  you, behind you. Each has a short trail and a line down to the floor, so its
  height reads at a glance. Read from the track's own Atmos metadata (Dolby
  TrueHD and Dolby Digital Plus).
- **DTS:X** heights, lit by their real levels, and the objects of its IMAX
  Enhanced profiles, from the track's own lossless decode.
- **Every speaker of the track**, lit by how loud it is, for any track: 2.0,
  5.1, 7.1, DTS-HD MA, TrueHD, Dolby Digital and the rest. An Atmos track's 7.1
  base lights up too, under its objects. Meters along the bottom show each
  channel.

Nothing is played or changed: Soundstage reads the file from the server's own
disks a few seconds ahead of where the player is, and draws what's in it.

## How it works

1. It asks Jellyfin's sessions API, once a second, what's playing: the file,
   the audio track picked, and how far in it is. Between the player's reports
   (every 10 seconds from JellyELEC, and on every pause and seek) it carries
   the position on by the clock, counting from the moment of the report
   (Jellyfin's `LastPlaybackCheckIn`), so it doesn't lag behind by up to a
   second. The page closes small drifts gently and jumps only on a seek.
2. The page asks for the next 8 seconds of sound whenever it has less than 4
   left. Soundstage then:
   - reads the track's Atmos metadata straight from the file (`objects.rs`):
     each object's position, many times a second. No sound is decoded for this.
   - for DTS:X, decodes the track itself (`dts.rs`, with harletty's `dca`):
     the only way to its heights and objects. Every channel's level comes from
     the same decode.
   - decodes the sound with ffmpeg and measures each channel's level 25 times a
     second (`levels.rs`). The decoded sound is measured and thrown away.
3. The page draws it all, smoothing objects between their updates.

The idea and the object reading come from [Skrin](https://github.com/basswaves/skrin)
by Basswaves; see [NOTICE.md](NOTICE.md).

## Running it

It runs in Docker, on the server Jellyfin runs on, and needs to see the media
at the same paths Jellyfin does.

1. Make a folder for it, such as `~/docker/soundstage`, and put
   [`compose.yaml`](compose.yaml) and [`.env.example`](.env.example) in it.
2. Copy `.env.example` to `.env`. In Jellyfin, go to **Dashboard › API Keys**,
   add a key called Soundstage, and put it in `JELLYFIN_API_KEY`.
3. In `compose.yaml`, replace the example volume with your media folders, copied
   from Jellyfin's own compose file, each ending in `:ro`.
4. Start it:
   ```bash
   docker compose up -d
   docker compose logs -f
   ```
5. Open `http://<server>:8098` and play something in Jellyfin.

### Settings (`.env`)

| Setting | What it does |
|---|---|
| `JELLYFIN_URL` | Jellyfin's address, such as `http://192.168.1.10:8096`. |
| `JELLYFIN_API_KEY` | A key from Jellyfin's Dashboard › API Keys. |
| `SOUNDSTAGE_FOLLOW` | Only follow sessions whose device or client name contains this, such as `JellyELEC`. Empty: the first movie or episode playing. |
| `SOUNDSTAGE_OFFSET_MS` | How many milliseconds after the picture the sound is heard, through your receiver. The page starts from this; its Sync buttons fine-tune it per browser. |
| `SOUNDSTAGE_PORT` | The page's port. 8098 by default. |
| `SOUNDSTAGE_PATH_MAP` | When Jellyfin's paths differ from this container's: `jellyfin-prefix=here-prefix`, comma separated. |
| `SOUNDSTAGE_DEMO_FILE` | A file to loop while nothing is playing, to try the page. |

## What it can and can't show

- **Objects:** Dolby TrueHD Atmos and Dolby Digital Plus Atmos, and DTS:X's
  IMAX Enhanced profiles, in Matroska files (`.mkv`). Standard DTS:X (7.1.4)
  has heights but no objects. The IMAX layouts are worked out from testing, not
  a published specification, and the page says so. Auro-3D shows its channels.
- **Channels:** any track ffmpeg can decode.
- **Timing** follows Jellyfin's position reports, counted from when each was
  made. What's left is your receiver's processing time: the Sync buttons, or
  `SOUNDSTAGE_OFFSET_MS`, move the view later to match what you hear.

## Building it yourself

```bash
cargo test
cargo run --release
```

Pushing to `main` builds `ghcr.io/<owner>/soundstage:latest`
(`.github/workflows/docker.yaml`).

## Licence

Soundstage's own code is MIT ([LICENSE](LICENSE)). The DTS decoder in
`vendor/dca` is LGPL-2.1-or-later. For it and the other code from others, see
[NOTICE.md](NOTICE.md).
