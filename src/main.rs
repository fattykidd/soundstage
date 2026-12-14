//! Soundstage: a live view of a film's sound, for the movie playing in Jellyfin.
//!
//! It follows a Jellyfin session (`jellyfin.rs`), reads the playing file from
//! the server's own disks a few seconds ahead of the playhead, and serves a web
//! page that draws the room: Atmos objects where the mix puts them
//! (`objects.rs`), and every speaker of the track lit by how loud it is
//! (`levels.rs`).

mod dts;
mod jellyfin;
mod levels;
mod media;
mod mkv;
mod objects;
mod setup;

use axum::extract::{Query, State};
use axum::http::{StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{Mutex, RwLock};

use jellyfin::{Jellyfin, Position};
use media::{AudioStream, Kind, TrackSource};

const PAGE: &str = include_str!("../web/index.html");
/// How often Jellyfin is asked what's playing.
const POLL: Duration = Duration::from_secs(1);
/// Allowance for Jellyfin's answer to arrive, on top of POLL.
const REPORT_LATENCY: Duration = Duration::from_millis(500);
/// The longest stretch read at once.
const MAX_WINDOW_SECONDS: f64 = 15.0;

struct Config {
    port: u16,
    ffmpeg: String,
    ffprobe: String,
    jellyfin: Option<Jellyfin>,
    /// Jellyfin's path prefixes and where they are here, for when the two differ.
    path_map: Vec<(String, String)>,
    /// A file to loop when nothing is playing, to try the page without Jellyfin.
    demo_file: Option<String>,
    /// How much later than the picture the room's sound is heard (the receiver's
    /// processing), so the page can follow the sound, not the player: the
    /// page's starting sync, which each viewer can then adjust.
    offset_ms: i64,
}

impl Config {
    fn from_env() -> Config {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        let jellyfin = match (var("JELLYFIN_URL"), var("JELLYFIN_API_KEY")) {
            (Some(url), Some(key)) => Some(Jellyfin::new(&url, &key, var("SOUNDSTAGE_FOLLOW"))),
            _ => None,
        };
        let path_map = var("SOUNDSTAGE_PATH_MAP")
            .map(|map| {
                map.split(',')
                    .filter_map(|pair| pair.split_once('='))
                    .map(|(from, to)| (from.trim().to_string(), to.trim().to_string()))
                    .collect()
            })
            .unwrap_or_default();
        Config {
            port: var("SOUNDSTAGE_PORT")
                .and_then(|p| p.parse().ok())
                .unwrap_or(8098),
            ffmpeg: setup::find_tool(var("FFMPEG"), "ffmpeg"),
            ffprobe: setup::find_tool(var("FFPROBE"), "ffprobe"),
            jellyfin,
            path_map,
            demo_file: var("SOUNDSTAGE_DEMO_FILE"),
            offset_ms: var("SOUNDSTAGE_OFFSET_MS")
                .and_then(|o| o.parse().ok())
                .unwrap_or(0),
        }
    }

    fn local_path(&self, path: &str) -> String {
        for (from, to) in &self.path_map {
            if let Some(rest) = path.strip_prefix(from.as_str()) {
                // A Windows Jellyfin's paths ("D:\Movies\A.mkv") mapped into a Linux
                // container: the rest of the path takes the container's separators. Only
                // for a Windows prefix, so a Linux file name with a backslash in it is kept.
                if from.contains('\\') && to.starts_with('/') {
                    return format!("{to}{}", rest.replace('\\', "/"));
                }
                return format!("{to}{rest}");
            }
        }
        path.to_string()
    }
}

/// What the page is showing.
#[derive(Clone)]
struct Current {
    /// The Jellyfin item, or the demo file.
    key: String,
    title: String,
    path: String,
    stream: AudioStream,
    kind: Kind,
    position: Position,
    duration: Option<f64>,
    /// The demo file, looping.
    demo: bool,
}

impl Current {
    fn position(&self) -> f64 {
        let position = self.position.now();
        match (self.demo, self.duration) {
            (true, Some(length)) if length > 0.0 => position % length,
            _ => position,
        }
    }
}

struct App {
    config: Config,
    current: RwLock<Option<Current>>,
    /// The track last asked about directly (`/api/track`), whatever is followed.
    asked: Mutex<Option<Current>>,
    /// The file objects are read from, kept open between windows.
    track: Mutex<Option<(String, usize, Option<TrackSource>)>>,
}

#[tokio::main]
async fn main() {
    let settings_file = setup::load_settings_file();
    // HTTPS to Jellyfin, where it's used, goes through rustls with ring, which
    // builds on every system without extra tools. (ring lacks rustls's newer
    // post-quantum key exchange, hence the deprecation; a Jellyfin on the home
    // network doesn't need it.)
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    // The truehd parser notes every oddity it meets in a track's metadata (such
    // as "drc_start_up_gain too large"), many times a second. They don't affect
    // the objects, so only its errors are shown. RUST_LOG overrides this.
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,truehd=error"));
    tracing_subscriber::fmt()
        .with_target(false)
        .with_env_filter(filter)
        .init();
    let config = Config::from_env();
    tracing::info!("Soundstage {}", env!("CARGO_PKG_VERSION"));
    if let Some(file) = settings_file {
        tracing::info!("Settings from {}", file.display());
    }
    tracing::info!("Using {} and {}", config.ffmpeg, config.ffprobe);
    if config.jellyfin.is_none() && config.demo_file.is_none() {
        tracing::warn!(
            "Neither JELLYFIN_URL and JELLYFIN_API_KEY nor SOUNDSTAGE_DEMO_FILE is set (in soundstage.env or the environment): nothing to show."
        );
    }
    let port = config.port;
    let app = Arc::new(App {
        config,
        current: RwLock::new(None),
        asked: Mutex::new(None),
        track: Mutex::new(None),
    });
    tokio::spawn(follow(app.clone()));

    let router = Router::new()
        .route("/", get(|| async { Html(PAGE) }))
        .route("/api/now", get(now))
        .route("/api/window", get(window))
        .route("/api/track", get(track))
        .with_state(app);
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port))
        .await
        .expect("port");
    tracing::info!("Soundstage on port {port}");
    axum::serve(listener, router).await.expect("server");
}

/// Keeps `current` in step with what's playing.
async fn follow(app: Arc<App>) {
    let mut interval = tokio::time::interval(POLL);
    let mut last_error = String::new();
    loop {
        interval.tick().await;
        let playing = match &app.config.jellyfin {
            Some(jellyfin) => match jellyfin.now_playing().await {
                Ok(playing) => playing,
                Err(error) => {
                    let message = error.to_string();
                    if message != last_error {
                        tracing::warn!("Couldn't ask Jellyfin what's playing: {message}");
                        last_error = message;
                    }
                    None
                }
            },
            None => None,
        };

        let mut current = app.current.write().await;
        match playing {
            Some(playing) => {
                let path = app.config.local_path(&playing.path);
                let key = format!("{}:{:?}", playing.item_id, playing.audio_stream);
                match current.as_mut() {
                    Some(shown) if shown.key == key => {
                        // A report noticed now was made since the last poll. A check-in
                        // time older than that isn't this report's own (Jellyfin's can lag):
                        // the middle of the poll is the best guess then.
                        let now = std::time::Instant::now();
                        let oldest = now.checked_sub(POLL + REPORT_LATENCY).unwrap_or(now);
                        let at = if playing.reported_at >= oldest {
                            playing.reported_at
                        } else {
                            now.checked_sub(POLL / 2).unwrap_or(now)
                        };
                        shown.position.update(playing.position, at, playing.paused)
                    }
                    _ => {
                        *current = start(
                            &app.config,
                            key,
                            playing.title,
                            &path,
                            playing.audio_stream,
                            false,
                        )
                        .await;
                        if let Some(shown) = current.as_mut() {
                            shown.position = Position::new(
                                playing.position,
                                playing.reported_at,
                                playing.paused,
                            );
                            tracing::info!(
                                "Following {} on {}: {}",
                                shown.title,
                                playing.device,
                                shown.stream.describe()
                            );
                        }
                    }
                }
            }
            None => match &app.config.demo_file {
                Some(demo) if current.as_ref().is_none_or(|c| !c.demo) => {
                    let title = std::path::Path::new(demo)
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string());
                    *current = start(
                        &app.config,
                        demo.clone(),
                        title.unwrap_or_default(),
                        demo,
                        None,
                        true,
                    )
                    .await;
                }
                Some(_) => {}
                None => *current = None,
            },
        }
    }
}

/// What to show for a file: its audio stream (the one asked for, or the first).
async fn start(
    config: &Config,
    key: String,
    title: String,
    path: &str,
    stream: Option<usize>,
    demo: bool,
) -> Option<Current> {
    let info = match media::probe(&config.ffprobe, path).await {
        Ok(info) => info,
        Err(error) => {
            tracing::warn!("Couldn't read {path}: {error}");
            return None;
        }
    };
    let mut chosen = stream
        .and_then(|i| info.audio.iter().find(|s| s.index == i))
        .or(info.audio.first())?
        .clone();
    // What the track holds is read from the track itself, not ffprobe's profile (`media::kind`).
    let (file, probed, duration) = (path.to_string(), chosen.clone(), info.duration);
    let kind = tokio::task::spawn_blocking(move || media::kind(&file, &probed, duration))
        .await
        .unwrap_or(Kind::Channels);
    if matches!(kind, Kind::Atmos(_)) && !chosen.profile.contains("Atmos") {
        chosen.profile = match chosen.profile.as_str() {
            "" => "Dolby Atmos".to_string(),
            profile => format!("{profile} + Dolby Atmos"),
        };
    }
    Some(Current {
        key,
        title,
        path: path.to_string(),
        kind,
        stream: chosen,
        position: Position::new(0.0, std::time::Instant::now(), false),
        duration: info.duration,
        demo,
    })
}

/// What a track is, for the page and for players asking about one.
#[derive(Serialize)]
struct Track {
    title: String,
    format: String,
    /// The format in parts, for badges; the first is the immersive format, if any.
    badges: Vec<String>,
    /// "atmos", "dtsx" or "channels".
    kind: &'static str,
    /// Whether objects can turn up: Atmos, and DTS:X's IMAX profiles.
    objects: bool,
    /// The layout rests on testing rather than a published specification.
    experimental: bool,
}

impl Track {
    fn of(c: &Current) -> Track {
        Track {
            title: c.title.clone(),
            format: match &c.kind {
                Kind::DtsX { format, .. } => format.clone(),
                _ => c.stream.describe(),
            },
            badges: c.kind.badges(&c.stream),
            kind: match c.kind {
                Kind::Atmos(_) => "atmos",
                Kind::DtsX { .. } => "dtsx",
                Kind::Channels => "channels",
            },
            objects: matches!(
                c.kind,
                Kind::Atmos(_)
                    | Kind::DtsX {
                        has_objects: true,
                        ..
                    }
            ),
            experimental: matches!(
                c.kind,
                Kind::DtsX {
                    experimental: true,
                    ..
                }
            ),
        }
    }
}

#[derive(Serialize)]
struct Now {
    playing: bool,
    #[serde(flatten)]
    track: Option<Track>,
    position: f64,
    paused: bool,
    duration: Option<f64>,
    demo: bool,
    /// SOUNDSTAGE_OFFSET_MS: the page's starting sync.
    offset_ms: i64,
}

/// What the page shows: the session followed, and where it is.
async fn now(State(app): State<Arc<App>>) -> Json<Now> {
    let current = app.current.read().await;
    Json(Now {
        playing: current.is_some(),
        track: current.as_ref().map(Track::of),
        position: current.as_ref().map_or(0.0, Current::position),
        paused: current.as_ref().is_some_and(|c| c.position.paused()),
        duration: current.as_ref().and_then(|c| c.duration),
        demo: current.as_ref().is_some_and(|c| c.demo),
        offset_ms: app.config.offset_ms,
    })
}

/// A track asked about directly, by Jellyfin item, version and audio stream,
/// whatever session Soundstage follows: how a player such as JellyELEC draws the
/// sound of what it plays itself.
#[derive(Deserialize)]
struct TrackQuery {
    item: Option<String>,
    source: Option<String>,
    stream: Option<usize>,
}

/// What a track is: `/api/track?item=…&source=…&stream=…`.
async fn track(State(app): State<Arc<App>>, Query(query): Query<TrackQuery>) -> Response {
    match resolve(&app, &query).await {
        Ok(current) => Json(Track::of(&current)).into_response(),
        Err(response) => response,
    }
}

/// The track a request is about: the one asked for, or else the session followed.
async fn resolve(app: &App, query: &TrackQuery) -> Result<Current, Response> {
    let Some(item) = query.item.as_deref() else {
        return app
            .current
            .read()
            .await
            .clone()
            .ok_or_else(|| (StatusCode::NOT_FOUND, "Nothing is playing").into_response());
    };
    let key = format!("{item}:{:?}:{:?}", query.source, query.stream);
    let mut asked = app.asked.lock().await;
    if let Some(current) = asked.as_ref().filter(|c| c.key == key) {
        return Ok(current.clone());
    }
    let Some(jellyfin) = &app.config.jellyfin else {
        return Err((StatusCode::SERVICE_UNAVAILABLE, "Jellyfin isn't set up").into_response());
    };
    let found = jellyfin
        .item(item, query.source.as_deref())
        .await
        .map_err(|error| {
            tracing::warn!("Couldn't ask Jellyfin about {item}: {error}");
            (StatusCode::BAD_GATEWAY, "Couldn't reach Jellyfin").into_response()
        })?;
    let Some((title, path)) = found else {
        return Err((StatusCode::NOT_FOUND, "No such item").into_response());
    };
    let path = app.config.local_path(&path);
    let current = start(&app.config, key, title, &path, query.stream, false)
        .await
        .ok_or_else(|| (StatusCode::NOT_FOUND, "Couldn't read the file").into_response())?;
    tracing::info!(
        "Asked about {}: {}",
        current.title,
        Track::of(&current).format
    );
    *asked = Some(current.clone());
    Ok(current)
}

#[derive(Deserialize)]
struct WindowQuery {
    from: f64,
    seconds: f64,
    // As in `TrackQuery`. (Not flattened: serde's flatten loses the numbers'
    // types in a query string.)
    item: Option<String>,
    source: Option<String>,
    stream: Option<usize>,
}

#[derive(Serialize)]
struct Window {
    from: f64,
    to: f64,
    levels: Option<levels::LevelWindow>,
    objects: Option<objects::ObjectWindow>,
}

/// The sound of `from..from+seconds` of what's playing: channel levels, and
/// objects for an Atmos or DTS:X track.
async fn window(State(app): State<Arc<App>>, Query(query): Query<WindowQuery>) -> Response {
    let asked = TrackQuery {
        item: query.item.clone(),
        source: query.source.clone(),
        stream: query.stream,
    };
    let current = match resolve(&app, &asked).await {
        Ok(current) => current,
        Err(response) => return response,
    };
    let from = query.from.max(0.0);
    let seconds = query.seconds.clamp(0.1, MAX_WINDOW_SECONDS);

    let (levels, objects) = match current.kind {
        // DTS:X's heights only come out of its own decode, which measures every channel too.
        Kind::DtsX { .. } => match read_dts(&app, &current, from, seconds).await {
            Some(window) => (Some(window.levels), window.objects),
            None => (None, None),
        },
        Kind::Atmos(codec) => tokio::join!(
            read_levels(&app, &current, from, seconds),
            read_atmos(&app, &current, codec, from, seconds)
        ),
        Kind::Channels => (read_levels(&app, &current, from, seconds).await, None),
    };
    let mut response = Json(Window {
        from,
        to: from + seconds,
        levels,
        objects,
    })
    .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, "no-store".parse().expect("header"));
    response
}

async fn read_levels(
    app: &App,
    current: &Current,
    from: f64,
    seconds: f64,
) -> Option<levels::LevelWindow> {
    let stream = &current.stream;
    levels::read_window(
        &app.config.ffmpeg,
        &current.path,
        stream.index,
        &stream.layout,
        stream.channels,
        from,
        seconds,
    )
    .await
    .map_err(|e| tracing::warn!("Couldn't measure {}: {e}", current.title))
    .ok()
}

async fn read_atmos(
    app: &App,
    current: &Current,
    codec: objects::Codec,
    from: f64,
    seconds: f64,
) -> Option<objects::ObjectWindow> {
    with_track(app, current, |source| {
        objects::read_window(&mut source.mkv, source.track, codec, from, from + seconds)
    })
    .await
    .map_err(|e| tracing::warn!("Couldn't read the objects of {}: {e}", current.title))
    .ok()
}

async fn read_dts(app: &App, current: &Current, from: f64, seconds: f64) -> Option<dts::DtsWindow> {
    with_track(app, current, |source| {
        dts::read_window(&mut source.mkv, source.track, from, seconds)
    })
    .await
    .map_err(|e| tracing::warn!("Couldn't decode {}: {e}", current.title))
    .ok()
}

/// Runs `read` on the playing track, kept open between windows.
async fn with_track<T>(
    app: &App,
    current: &Current,
    read: impl FnOnce(&mut TrackSource) -> std::io::Result<T>,
) -> std::io::Result<T> {
    let mut open = app.track.lock().await;
    let stale = open
        .as_ref()
        .is_none_or(|(path, index, _)| path != &current.path || *index != current.stream.index);
    if stale {
        let source = media::track_source(&current.path, &current.stream);
        *open = Some((current.path.clone(), current.stream.index, source));
    }
    let Some((_, _, Some(source))) = open.as_mut() else {
        return Err(std::io::Error::other(
            "the track can't be read from the file",
        ));
    };
    // The reading is blocking: done in place, as one window is read at a time.
    tokio::task::block_in_place(|| read(source))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jellyfin_paths_are_mapped_to_this_container() {
        let config = Config {
            port: 0,
            ffmpeg: String::new(),
            ffprobe: String::new(),
            jellyfin: None,
            path_map: vec![("/data/".into(), "/media/".into())],
            demo_file: None,
            offset_ms: 0,
        };
        assert_eq!(
            config.local_path("/data/Movies1/A.mkv"),
            "/media/Movies1/A.mkv"
        );
        assert_eq!(config.local_path("/other/B.mkv"), "/other/B.mkv");
    }

    #[test]
    fn a_windows_jellyfin_s_paths_are_mapped_into_a_linux_container() {
        let config = Config {
            port: 0,
            ffmpeg: String::new(),
            ffprobe: String::new(),
            jellyfin: None,
            path_map: vec![
                ("D:\\".into(), "/mnt/d/".into()),
                ("F:\\".into(), "/mnt/f/".into()),
            ],
            demo_file: None,
            offset_ms: 0,
        };
        assert_eq!(
            config.local_path("F:\\JELLYFIN 2\\Movies\\Dune (2021)\\Dune.mkv"),
            "/mnt/f/JELLYFIN 2/Movies/Dune (2021)/Dune.mkv"
        );
        assert_eq!(config.local_path("E:\\X.mkv"), "E:\\X.mkv");
    }

    #[test]
    fn a_linux_mapping_keeps_backslashes_in_file_names() {
        let config = Config {
            port: 0,
            ffmpeg: String::new(),
            ffprobe: String::new(),
            jellyfin: None,
            path_map: vec![("/data/".into(), "/media/".into())],
            demo_file: None,
            offset_ms: 0,
        };
        assert_eq!(config.local_path("/data/AC\\DC.mkv"), "/media/AC\\DC.mkv");
    }
}
