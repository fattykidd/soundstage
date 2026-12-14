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

Soundstage runs on the machine Jellyfin runs on (or any machine that can read
the same media at the same paths), in Docker or on its own.

### With Docker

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

**Jellyfin on Windows, Soundstage in Docker Desktop.** Jellyfin then reports
Windows paths, such as `D:\Movies\A.mkv`. Mount the drives read-only and map
them with `SOUNDSTAGE_PATH_MAP`. Docker Desktop reaches Jellyfin on the same PC
at `host.docker.internal`, and publishing the port is more dependable there than
`network_mode: host`:

```yaml
    # in compose.yaml, instead of network_mode: host
    ports:
      - "8098:8098"
    volumes:
      - { type: bind, source: "D:/", target: /mnt/d, read_only: true }
      - { type: bind, source: "E:/", target: /mnt/e, read_only: true }
```

```ini
# .env
JELLYFIN_URL=http://host.docker.internal:8096
SOUNDSTAGE_PATH_MAP='D:\=/mnt/d/,E:\=/mnt/e/'
```

Keep the single quotes: they keep the `\` as it is, in Docker Compose and in
`soundstage.env` alike.

Add Jellyfin's base URL to `JELLYFIN_URL` if it has one (Dashboard › Networking),
such as `http://host.docker.internal:8096/jellyfin`.

### Without Docker (Linux, Windows, macOS)

Each [release](https://github.com/fattykidd/soundstage/releases) has a download
for Linux (x86-64 and ARM, such as a Raspberry Pi or a NAS), Windows and macOS
(Apple silicon and Intel). It's one program with the page built in.

1. **Unpack it** somewhere it can stay, such as `/opt/soundstage`,
   `C:\Program Files\Soundstage` or `~/Applications/Soundstage`.
2. **Settings:** copy `soundstage.env.example` to `soundstage.env`, in the same
   folder, and fill it in as for Docker (an API key from Jellyfin's
   **Dashboard › API Keys**).
3. **ffmpeg** decodes the sound. Soundstage finds Jellyfin's own copy where
   Jellyfin keeps it (`/usr/lib/jellyfin-ffmpeg`, `C:\Program Files\Jellyfin\Server`,
   the Jellyfin app on macOS), or ffmpeg on the PATH. Elsewhere, set `FFMPEG` and
   `FFPROBE` in `soundstage.env`.
4. **Paths:** where Jellyfin runs on the same machine outside Docker, the paths
   it reports are already right. Where Jellyfin is in Docker and Soundstage
   isn't, map one to the other with `SOUNDSTAGE_PATH_MAP`, for example
   `/data/Movies=/mnt/Movies`.
5. **Run it** and open `http://<this machine>:8098`. The first lines it prints
   say which settings file and which ffmpeg it found.

**Starting it with the machine**

- **Linux (systemd):** save as `/etc/systemd/system/soundstage.service`, then
  `sudo systemctl enable --now soundstage`:
  ```ini
  [Unit]
  Description=Soundstage
  After=network-online.target

  [Service]
  ExecStart=/opt/soundstage/soundstage
  WorkingDirectory=/opt/soundstage
  User=jellyfin
  Restart=on-failure

  [Install]
  WantedBy=multi-user.target
  ```
  `User=` should be a user that can read your media; Jellyfin's own user can.
- **Windows:** in Task Scheduler, **Create Task**: run whether the user is
  logged on or not, trigger **At startup**, action **Start a program**:
  `C:\Program Files\Soundstage\soundstage.exe`, with **Start in** set to that
  folder. Windows may warn that the program is unrecognised the first time it
  runs; it isn't signed.
- **macOS:** the downloads aren't signed, so clear the download flag once:
  `xattr -d com.apple.quarantine ~/Applications/Soundstage/soundstage`. To
  start it at login, add it in **System Settings › General › Login Items**, or
  use a launch agent that runs it with its folder as the working directory.

### Settings (`.env`, or `soundstage.env` without Docker)

| Setting | What it does |
|---|---|
| `JELLYFIN_URL` | Jellyfin's address, such as `http://192.168.1.10:8096`. |
| `JELLYFIN_API_KEY` | A key from Jellyfin's Dashboard › API Keys. |
| `SOUNDSTAGE_FOLLOW` | Only follow sessions whose device or client name contains this, such as `JellyELEC`. Empty: the first movie or episode playing. |
| `SOUNDSTAGE_OFFSET_MS` | How many milliseconds after the picture the sound is heard, through your receiver. The page starts from this; its Sync buttons fine-tune it per browser. |
| `SOUNDSTAGE_PORT` | The page's port. 8098 by default. |
| `SOUNDSTAGE_PATH_MAP` | When Jellyfin's paths differ from this container's: `jellyfin-prefix=here-prefix`, comma separated. A Windows Jellyfin's paths can be mapped into the container too, such as `D:\=/mnt/d/`: the rest of the path then takes `/`. |
| `SOUNDSTAGE_DEMO_FILE` | A file to loop while nothing is playing, to try the page. |
| `FFMPEG`, `FFPROBE` | Where ffmpeg and ffprobe are, when Soundstage can't find them. |

## On an Unfolded Circle remote

Firmware 2.14 and later can show web pages ("web views") on Remote Two and Remote 3.
Soundstage has a layout for them: add `?remote` to its address.

1. In the remote's web configurator, go to **Entities › Web views › Add web view**.
   Name it Soundstage and give it the address, for example
   `http://192.168.1.10:8098/?remote` (your server's address, and Soundstage's port).
2. Put it where you want it: on a page, or as a **Web view** widget in an activity's
   user interface (your film activity, so it's there while a film plays). A widget needs
   at least 3 × 3 of the grid; a small one shows just the room. Tap it for full screen.

On the remote:

- **OK** (or a tap) switches between the room and big meters.
- **Left** and **right** nudge the sync by 25 ms, as the page's Sync buttons do. The
  remote keeps its own setting, apart from any browser's.
- The page draws at most 30 frames a second, with shorter trails, to spare the
  remote's battery. When the remote's display comes back on, the page catches up with
  the film at once.

## What it can and can't show

- **Objects:** Dolby TrueHD Atmos and Dolby Digital Plus Atmos, and DTS:X's
  IMAX Enhanced profiles, in Matroska files (`.mkv`). Standard DTS:X (7.1.4)
  has heights but no objects. The IMAX layouts are worked out from testing, not
  a published specification, and the page says so. Auro-3D shows its channels.
- **Channels:** any track ffmpeg can decode.
- **Timing** follows Jellyfin's position reports, counted from when each was
  made. What's left is your receiver's processing time: the Sync buttons, or
  `SOUNDSTAGE_OFFSET_MS`, move the view later to match what you hear.

## For players: the API

The page uses these, and players can too (JellyELEC's Sound view does):

- `GET /api/now`: what the followed session is playing, and where.
- `GET /api/track?item=<id>&source=<version id>&stream=<audio stream index>`:
  what a track is (format, badges, whether it has objects), whatever session
  is followed. `stream` is the stream's index as Jellyfin numbers them.
- `GET /api/window?from=<seconds>&seconds=<up to 15>`: a stretch of sound:
  `levels` (each speaker, its place and its level 25 times a second) and
  `objects` (each object's place and level, many times a second). Add `item`,
  `source` and `stream` as above to ask about a particular track.

## Building it yourself

```bash
cargo test
cargo run --release
```

Pushing to `main` builds `ghcr.io/<owner>/soundstage:latest`
(`.github/workflows/docker.yaml`). A tag such as `v0.4.0` also builds the
version's image, and the downloads for each system, attached to its release
with that version's notes from `CHANGELOG.md` (`.github/workflows/release.yaml`).

## Thanks

- [@andysub](https://github.com/andysub), for Windows Jellyfin paths in Docker
  ([#1](https://github.com/fattykidd/soundstage/pull/1)).

## Licence

Soundstage's own code is MIT ([LICENSE](LICENSE)). The DTS decoder in
`vendor/dca` is LGPL-2.1-or-later. For it and the other code from others, see
[NOTICE.md](NOTICE.md).
