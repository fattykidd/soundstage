//! Where Soundstage's settings and tools come from when it runs outside Docker.
//!
//! In Docker, the settings are the container's environment (`.env` beside
//! `compose.yaml`) and ffmpeg is in the image. Run directly, on Linux, Windows or
//! macOS, the settings are read from a `soundstage.env` file (next to the program,
//! or in the folder it's started from) and ffmpeg is looked for on the PATH and
//! then where Jellyfin keeps its own copy.

use std::path::{Path, PathBuf};

/// The settings file's name.
pub const SETTINGS_FILE: &str = "soundstage.env";

/// Reads `soundstage.env` into the environment, if there is one. Settings
/// already in the environment win. Returns the file read.
pub fn load_settings_file() -> Option<PathBuf> {
    let beside_program = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(SETTINGS_FILE)));
    let here = std::env::current_dir()
        .ok()
        .map(|dir| dir.join(SETTINGS_FILE));
    let file = [beside_program, here]
        .into_iter()
        .flatten()
        .find(|path| path.is_file())?;
    match dotenvy::from_path(&file) {
        Ok(()) => Some(file),
        Err(error) => {
            eprintln!("Couldn't read {}: {error}", file.display());
            None
        }
    }
}

/// Where Jellyfin's own ffmpeg is installed, by system.
const JELLYFIN_FOLDERS: &[&str] = &[
    "/usr/lib/jellyfin-ffmpeg",
    "/usr/share/jellyfin-ffmpeg",
    "/opt/jellyfin/ffmpeg",
    "/Applications/Jellyfin.app/Contents/MacOS",
    "C:\\Program Files\\Jellyfin\\Server",
    "C:\\ProgramData\\Jellyfin\\Server",
];

/// A tool (ffmpeg or ffprobe): the setting if given, else the first found on the
/// PATH or in Jellyfin's folders, else the bare name (and an error when run).
pub fn find_tool(setting: Option<String>, name: &str) -> String {
    if let Some(tool) = setting {
        return tool;
    }
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };
    let on_path = std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths)
                .map(|dir| dir.join(&file))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let in_jellyfin = JELLYFIN_FOLDERS
        .iter()
        .map(|dir| Path::new(dir).join(&file));
    on_path
        .into_iter()
        .chain(in_jellyfin)
        .find(|path| path.is_file())
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_given_in_the_settings_is_used_as_is() {
        assert_eq!(
            find_tool(Some("/opt/x/ffmpeg".into()), "ffmpeg"),
            "/opt/x/ffmpeg"
        );
    }

    #[test]
    fn a_tool_that_isnt_anywhere_is_left_to_the_system() {
        assert_eq!(find_tool(None, "no-such-tool-here"), "no-such-tool-here");
    }
}
