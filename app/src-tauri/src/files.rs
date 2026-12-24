//! Browsing the device's two filesystems and moving files between them and the computer.
//!
//! The device exposes its own storage (projects, samples, the factory library) and the SD
//! card (`IMPORT`, `EXPORT`, `BKUP`, firmware) as separate volumes. Paths here are
//! relative to whichever volume is named; [`qualify`] turns them into device paths.

use std::path::PathBuf;

use serde::Serialize;
use sp404_formats::{Sample, audio};
use sp404_proto::fileapi;
use tauri::{AppHandle, Emitter, State};

use std::sync::{Arc, Mutex};

use crate::AppState;
use crate::audio::{self as sound, AudioOutput, Monitor, Player, Sound, SoundCache};
use crate::commands::{CmdResult, Failure, with_device};

/// Progress of the transfer in flight, sent to the frontend as `transfer`.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Transfer {
    name: String,
    done: u64,
    total: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    name: String,
    /// Path within the volume.
    path: String,
    is_dir: bool,
    /// Bytes, or `None` until [`file_sizes`] is asked; always `None` for directories.
    size: Option<u64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Listing {
    volume: String,
    path: String,
    entries: Vec<Entry>,
    /// Only the device's own storage reports free space; the card refuses the call.
    free_kb: Option<u32>,
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

/// Turn a volume name and a path inside it into a path the device's file API takes.
pub(crate) fn qualify(volume: &str, path: &str) -> Result<String, Failure> {
    if path.split(['/', '\\']).any(|part| part == "..") {
        return Err(Failure::Other(format!(
            "{path} is not a path on the device"
        )));
    }
    match volume {
        "internal" => Ok(path.to_string()),
        "card" => Ok(format!("{}{path}", fileapi::CARD)),
        other => Err(Failure::Other(format!("no volume called {other:?}"))),
    }
}

fn file_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

/// List a directory on one volume; `path` is `""` for its root.
#[tauri::command]
pub async fn list_volume(
    state: State<'_, AppState>,
    volume: String,
    path: String,
) -> CmdResult<Listing> {
    with_device(&state, move |dev| {
        let base = qualify(&volume, &path)?;
        let mut entries = Vec::new();
        // The listing carries no sizes, and a stat per file takes seconds in a folder of
        // hundreds (each one searches the whole directory), so sizes come separately.
        for e in dev.list_dir(&base)? {
            if is_mac_metadata(&e.name) {
                continue;
            }
            entries.push(Entry {
                path: join(&path, &e.name),
                is_dir: e.is_dir(),
                name: e.name,
                size: None,
            });
        }
        entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.cmp(&b.name)));
        let free_kb = if volume == "internal" {
            Some(dev.free_kb()?)
        } else {
            None
        };
        Ok(Listing {
            volume,
            path,
            entries,
            free_kb,
        })
    })
    .await
}

/// Sizes of files in bytes, in the order asked; `None` for one that has gone.
#[tauri::command]
pub async fn file_sizes(
    state: State<'_, AppState>,
    volume: String,
    paths: Vec<String>,
) -> CmdResult<Vec<Option<u64>>> {
    with_device(&state, move |dev| {
        paths
            .iter()
            .map(|p| Ok(dev.stat(&qualify(&volume, p)?)?.map(|s| u64::from(s.size))))
            .collect()
    })
    .await
}

/// What a Mac leaves on any card it touches: an AppleDouble `._name` beside each file,
/// and folders for Spotlight, the Trash and file events. None of it is audio.
fn is_mac_metadata(name: &str) -> bool {
    name.starts_with("._")
        || matches!(name, ".DS_Store" | ".Spotlight-V100" | ".Trashes" | ".fseventsd")
}

fn emit(app: &AppHandle, name: &str, done: u64, total: u64) {
    let _ = app.emit(
        "transfer",
        Transfer {
            name: name.to_string(),
            done,
            total,
        },
    );
}

/// Copy a file off the device into `local`.
#[tauri::command]
pub async fn download_file(
    app: AppHandle,
    state: State<'_, AppState>,
    volume: String,
    remote: String,
    local: String,
) -> CmdResult<u64> {
    with_device(&state, move |dev| {
        let path = qualify(&volume, &remote)?;
        let name = file_name(&remote);
        let data = dev.read_file_with(&path, |done, total| emit(&app, &name, done, total))?;
        std::fs::write(&local, &data)
            .map_err(|e| Failure::Other(format!("writing {local}: {e}")))?;
        Ok(data.len() as u64)
    })
    .await
}

/// Copy a local file onto the device at `remote`, replacing it if it exists.
#[tauri::command]
pub async fn upload_file(
    app: AppHandle,
    state: State<'_, AppState>,
    local: String,
    volume: String,
    remote: String,
) -> CmdResult<u64> {
    with_device(&state, move |dev| {
        let path = qualify(&volume, &remote)?;
        let data =
            std::fs::read(&local).map_err(|e| Failure::Other(format!("reading {local}: {e}")))?;
        // Only the device's own storage answers the free-space call.
        if volume == "internal" {
            let free = u64::from(dev.free_kb()?) * 1024;
            if data.len() as u64 > free {
                return Err(Failure::Other(format!(
                    "{} needs more space than the device has free",
                    file_name(&local)
                )));
            }
        }
        let name = file_name(&remote);
        dev.write_file_with(&path, &data, |done, total| emit(&app, &name, done, total))?;
        Ok(data.len() as u64)
    })
    .await
}

/// Copy a whole folder off the device into `local`, keeping its layout.
#[tauri::command]
pub async fn download_folder(
    app: AppHandle,
    state: State<'_, AppState>,
    volume: String,
    remote: String,
    local: String,
) -> CmdResult<u64> {
    with_device(&state, move |dev| {
        let root = PathBuf::from(&local).join(file_name(&remote));
        let mut bytes = 0u64;
        let mut stack = vec![(remote.clone(), root)];
        while let Some((dir, target)) = stack.pop() {
            std::fs::create_dir_all(&target)
                .map_err(|e| Failure::Other(format!("creating {}: {e}", target.display())))?;
            for e in dev.list_dir(&qualify(&volume, &dir)?)? {
                if is_mac_metadata(&e.name) {
                    continue;
                }
                let child = join(&dir, &e.name);
                if e.is_dir() {
                    stack.push((child, target.join(&e.name)));
                    continue;
                }
                let data = dev.read_file_with(&qualify(&volume, &child)?, |done, total| {
                    emit(&app, &e.name, done, total)
                })?;
                let out = target.join(&e.name);
                std::fs::write(&out, &data)
                    .map_err(|err| Failure::Other(format!("writing {}: {err}", out.display())))?;
                bytes += data.len() as u64;
            }
        }
        Ok(bytes)
    })
    .await
}

/// Delete a file or a directory. On the card a directory goes with everything in it; on
/// the device's own storage, which holds the projects, only an empty one can go.
#[tauri::command]
pub async fn delete_path(
    app: AppHandle,
    state: State<'_, AppState>,
    volume: String,
    path: String,
    is_dir: bool,
) -> CmdResult<()> {
    with_device(&state, move |dev| {
        if path.trim_matches(['/', '\\']).is_empty() {
            return Err(Failure::Other("the root of a volume cannot be deleted".into()));
        }
        if !is_dir {
            dev.unlink(&qualify(&volume, &path)?)?;
        } else if volume == "card" {
            // The device only removes empty directories, so the files go first, then the
            // directories deepest first. Listing is quick but each unlink searches its
            // whole directory, so a big folder takes a while: the files are counted first
            // to show how far along it is.
            let mut dirs = Vec::new();
            let mut files = Vec::new();
            let mut stack = vec![path.clone()];
            while let Some(dir) = stack.pop() {
                for e in dev.list_dir(&qualify(&volume, &dir)?)? {
                    let child = join(&dir, &e.name);
                    if e.is_dir() {
                        stack.push(child);
                    } else {
                        files.push(child);
                    }
                }
                dirs.push(dir);
            }
            let total = files.len() as u64;
            for (i, file) in files.iter().enumerate() {
                emit(&app, &file_name(file), i as u64, total);
                dev.unlink(&qualify(&volume, file)?)?;
            }
            for dir in dirs.iter().rev() {
                dev.rmdir(&qualify(&volume, dir)?)?;
            }
        } else {
            dev.rmdir(&qualify(&volume, &path)?)?;
        }
        Ok(())
    })
    .await
}

/// Rename an entry within its directory.
#[tauri::command]
pub async fn rename_path(
    state: State<'_, AppState>,
    volume: String,
    path: String,
    name: String,
) -> CmdResult<()> {
    with_device(&state, move |dev| {
        if name.is_empty() || name.contains(['/', '\\']) {
            return Err(Failure::Other(format!("{name:?} is not a file name")));
        }
        let parent = match path.rfind('/') {
            Some(i) => path[..i].to_string(),
            None => String::new(),
        };
        dev.rename(
            &qualify(&volume, &path)?,
            &qualify(&volume, &join(&parent, &name))?,
        )?;
        Ok(())
    })
    .await
}

/// Create a directory inside `parent`.
#[tauri::command]
pub async fn create_dir(
    state: State<'_, AppState>,
    volume: String,
    parent: String,
    name: String,
) -> CmdResult<()> {
    with_device(&state, move |dev| {
        if name.is_empty() || name.contains(['/', '\\']) {
            return Err(Failure::Other(format!("{name:?} is not a folder name")));
        }
        dev.mkdir(&qualify(&volume, &join(&parent, &name))?)?;
        Ok(())
    })
    .await
}

/// Largest file worth pulling over just to hear it.
const PREVIEW_MAX_BYTES: u64 = 64 * 1024 * 1024;
/// Seconds of audio handed to the webview; long samples are cut short.
const PREVIEW_MAX_SECONDS: usize = 30;

fn extension(path: &str) -> String {
    file_name(path)
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
}

/// Whether a name looks like something [`preview_audio`] can decode.
pub fn playable(name: &str) -> bool {
    let ext = extension(name);
    ext == "smp" || audio::EXTENSIONS.contains(&ext.as_str())
}

/// Read a sound from the device and decode it for listening, cut at
/// [`PREVIEW_MAX_SECONDS`]. The device can only preview its own pads, so auditioning a
/// file means playing it on this computer.
fn decode_for_preview(dev: &sp404_device::Device, volume: &str, path: &str) -> Result<Sample, Failure> {
    let target = qualify(volume, path)?;
    let ext = extension(path);
    if !playable(path) {
        return Err(Failure::Other(format!(
            "{} is not a sound this app can play",
            file_name(path)
        )));
    }
    if let Some(stat) = dev.stat(&target)? {
        if u64::from(stat.size) > PREVIEW_MAX_BYTES {
            return Err(Failure::Other(format!(
                "{} is too big to preview",
                file_name(path)
            )));
        }
    }
    let bytes = dev.read_file(&target)?;
    // The device's own samples are RFWV, not a format the decoder knows.
    let mut sample = if ext == "smp" {
        Sample::from_smp(&bytes)?
    } else {
        audio::read_bytes(bytes, &ext)?.sample
    };
    let limit = PREVIEW_MAX_SECONDS * 48_000 * usize::from(sample.channels.max(1));
    sample.samples.truncate(limit);
    Ok(sample)
}

/// Cache key: by size as well as path, so a file overwritten in the Files tab (which
/// almost always changes its size) is read again rather than replayed stale.
pub fn sound_key(volume: &str, path: &str, size: Option<u32>) -> String {
    format!("{volume}:{path}:{size:?}")
}

/// Read and decode a sound into the preview cache, unless it is there already. Answers
/// its size in memory, so a folder preload can stop before it pushes its own sounds out.
#[tauri::command]
pub async fn sound_fetch(
    state: State<'_, AppState>,
    sounds: State<'_, Mutex<SoundCache>>,
    volume: String,
    path: String,
    size: Option<u32>,
) -> CmdResult<usize> {
    let key = sound_key(&volume, &path, size);
    if let Some(sound) = sounds.lock().unwrap().get(&key) {
        return Ok(sound.samples.len() * 2);
    }
    let sample = with_device(&state, move |dev| decode_for_preview(dev, &volume, &path)).await?;
    let sound = Arc::new(Sound { channels: sample.channels, samples: sample.samples });
    let bytes = sound.samples.len() * 2;
    sounds.lock().unwrap().insert(key, sound);
    Ok(bytes)
}

/// Whether a sound is in the preview cache, so it can play without waiting.
#[tauri::command]
pub fn sound_cached(
    sounds: State<'_, Mutex<SoundCache>>,
    volume: String,
    path: String,
    size: Option<u32>,
) -> bool {
    sounds.lock().unwrap().get(&sound_key(&volume, &path, size)).is_some()
}

/// Play a fetched sound on `output` (an id from [`sound_outputs`]; none picks one).
/// Answers the id the `sound-ended` event carries when it finishes.
#[tauri::command]
pub fn sound_play(
    sounds: State<'_, Mutex<SoundCache>>,
    player: State<'_, Player>,
    volume: String,
    path: String,
    size: Option<u32>,
    output: Option<String>,
) -> CmdResult<u64> {
    let sound = sounds
        .lock()
        .unwrap()
        .get(&sound_key(&volume, &path, size))
        .ok_or_else(|| format!("{} is not loaded", file_name(&path)))?;
    Ok(player.play(sound, output))
}

#[tauri::command]
pub fn sound_stop(player: State<'_, Player>) {
    player.stop();
}

/// Pass the SP-404MKII's USB audio through to `output` (none picks one), or stop with
/// `enabled` false. Answers the output's name.
#[tauri::command]
pub async fn sound_monitor(
    monitor: State<'_, Monitor>,
    enabled: bool,
    output: Option<String>,
) -> CmdResult<String> {
    let wanted = enabled.then_some(output);
    let monitor = monitor.inner().clone();
    // Opening audio devices can take a moment; keep it off the main thread.
    tauri::async_runtime::spawn_blocking(move || monitor.set(wanted))
        .await
        .map_err(|e| e.to_string())?
}

/// The computer's audio outputs, for the picker in Settings.
#[tauri::command]
pub async fn sound_outputs() -> CmdResult<Vec<AudioOutput>> {
    tauri::async_runtime::spawn_blocking(sound::outputs)
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_paths_from_the_root() {
        assert_eq!(join("", "ROLAND"), "ROLAND");
        assert_eq!(join("ROLAND", "SP-404MKII"), "ROLAND/SP-404MKII");
    }

    #[test]
    fn qualifies_each_volume() {
        assert_eq!(
            qualify("internal", "ROLAND").ok().as_deref(),
            Some("ROLAND")
        );
        assert_eq!(qualify("card", "IMPORT").ok().as_deref(), Some("SD:IMPORT"));
        assert_eq!(qualify("card", "").ok().as_deref(), Some("SD:"));
    }

    #[test]
    fn refuses_to_climb_out_of_a_volume() {
        assert!(qualify("internal", "ROLAND/../../etc/passwd").is_err());
        assert!(qualify("card", "IMPORT/..").is_err());
        assert!(qualify("nowhere", "IMPORT").is_err());
    }

    #[test]
    fn spots_sounds_it_can_play() {
        assert!(playable("IMPORT/kick.WAV"));
        assert!(playable("BANK1-01.SMP"));
        assert!(playable("loop.flac"));
        assert!(!playable("SP404MKII_APP0.bin"));
        assert!(!playable("PADCONF.BIN"));
        assert!(!playable("noextension"));
    }

    #[test]
    fn takes_the_last_segment_as_the_name() {
        assert_eq!(file_name("ROLAND/SP-404MKII/QSPI.bin"), "QSPI.bin");
        assert_eq!(file_name("QSPI.bin"), "QSPI.bin");
    }
}
