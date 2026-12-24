//! Custom theme: an optional CSS file in the app's config folder, laid over the colours in
//! styles.css. It is read at start and checked every second after that, so switching a
//! desktop theme that writes the file (see docs/themes.md) restyles the open window.

use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};

/// The file's name inside the config folder.
const FILE: &str = "theme.css";
/// Anything bigger is not a colour theme; ignoring it keeps a mistake from slowing the app.
const MAX_BYTES: u64 = 256 * 1024;
/// Event sent to the window with the new CSS, or null once the file is gone.
const EVENT: &str = "user-theme";

fn theme_path(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_config_dir().ok().map(|dir| dir.join(FILE))
}

/// The theme's CSS, if there is a readable file of a sensible size. A symlink is followed,
/// so the file can point at one a desktop theme writes elsewhere.
fn read(path: &Path) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    fs::read_to_string(path).ok()
}

/// The custom theme's CSS, or nothing to keep the built-in colours.
#[tauri::command]
pub fn user_theme(app: AppHandle) -> Option<String> {
    theme_path(&app).and_then(|p| read(&p))
}

/// Tell the window whenever the theme file appears, changes or goes away.
pub fn watch(app: AppHandle) {
    let Some(path) = theme_path(&app) else {
        return;
    };
    log::info!("custom theme file: {}", path.display());
    thread::Builder::new()
        .name("theme-watch".into())
        .spawn(move || {
            let mut last = read(&path);
            loop {
                thread::sleep(Duration::from_secs(1));
                let now = read(&path);
                if now != last {
                    log::info!(
                        "custom theme {}",
                        if now.is_some() { "loaded" } else { "removed" }
                    );
                    if let Err(e) = app.emit(EVENT, &now) {
                        log::warn!("could not send the new theme to the window: {e}");
                    }
                    last = now;
                }
            }
        })
        .map(drop)
        .unwrap_or_else(|e| log::warn!("could not start watching the theme file: {e}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_small_file_and_skips_missing_or_huge_ones() {
        let dir = std::env::temp_dir().join(format!("sparkymk2-theme-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join(FILE);

        assert_eq!(read(&file), None);

        fs::write(&file, ":root { --accent: #7d82d9; }").unwrap();
        assert_eq!(read(&file).as_deref(), Some(":root { --accent: #7d82d9; }"));

        fs::write(&file, vec![b' '; MAX_BYTES as usize + 1]).unwrap();
        assert_eq!(read(&file), None);

        assert_eq!(read(&dir), None, "a folder is not a theme");
        fs::remove_dir_all(&dir).unwrap();
    }
}
