//! The bank library: whole banks kept in a folder on the computer, to load into any bank
//! of the current project.
//!
//! An entry is a folder named after it, holding [`MANIFEST`], one WAV per pad (named as a
//! pad export names them) and one `PTNnn.BIN` per pattern of the bank, `nn` being the
//! pattern's pad 01–16. The manifest has the pads' settings, the bank's tempo and volume,
//! and which bank the entry was saved from.
//!
//! Loading replaces the whole target bank: its samples and patterns are cleared with the
//! unit's own Init for one bank, then the entry is written in. A pattern's notes on the
//! saved bank's pads move to the target bank; notes on other banks' pads are left out,
//! since the entry does not hold the sounds they play.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sp404_formats::pattern::{Event, NoteEdit};
use sp404_formats::{Pattern, Sample, audio, wav};
use sp404_proto::PadIndex;
use sp404_proto::control::InitScope;
use sp404_proto::pad::{BANKS, PADS_PER_BANK};
use sp404_proto::params::{self, Target};
use tauri::{AppHandle, Manager, State};

use crate::AppState;
use crate::commands::{CmdResult, Failure, with_device};
use crate::edit::{letter, store_import, write_all_while_away};
use crate::export::{SavedPad, apply, emit, label, pad_of, snapshot};

/// The file that makes a folder a library entry.
pub const MANIFEST: &str = "bank.json";
const FORMAT: &str = "sparkymk2-bank";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    format: String,
    version: u32,
    /// Informational: the project the bank came from.
    project: String,
    /// The bank it was saved from, `A`–`J`. Pattern notes on its pads are the ones that
    /// come along.
    bank: String,
    /// BPM × 100.
    tempo: u16,
    /// 0–127, as the app shows it.
    volume: u8,
    /// Pads with a sample. The label names the pad in the saved bank (`C05`).
    pads: Vec<SavedPad>,
    patterns: Vec<SavedPattern>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavedPattern {
    /// Pattern pad in the bank, 1–16.
    pad: u16,
    file: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryPad {
    /// 1–16.
    pad: u16,
    name: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryPattern {
    /// 1–16.
    pad: u16,
    /// Notes that come along when the bank is loaded.
    notes: usize,
    /// Notes on other banks' pads, which are left out.
    foreign: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BankEntry {
    /// The folder name.
    name: String,
    path: String,
    project: String,
    bank: String,
    tempo: u16,
    volume: u8,
    pads: Vec<EntryPad>,
    patterns: Vec<EntryPattern>,
    /// Size of the folder's files.
    bytes: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BankLibrary {
    dir: String,
    entries: Vec<BankEntry>,
    /// Folders that hold a manifest but could not be read, with the reason.
    skipped: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadSummary {
    pads: usize,
    patterns: usize,
    /// Notes left out because they play other banks' pads.
    dropped_notes: usize,
    /// Patterns left out because every note in them played other banks' pads.
    dropped_patterns: usize,
}

fn io(what: impl std::fmt::Display) -> impl FnOnce(std::io::Error) -> Failure {
    move |e| Failure::Other(format!("{what}: {e}"))
}

/// A name that is safe as a folder name on every system the app runs on.
fn clean_name(name: &str) -> Result<String, Failure> {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').trim().to_string();
    if cleaned.is_empty() {
        return Err("give it a name".to_string().into());
    }
    Ok(cleaned.chars().take(80).collect())
}

/// `name`, or `name (2)`, `name (3)`… whichever is free in `dir`.
fn free_name(dir: &Path, name: &str) -> String {
    let mut candidate = name.to_string();
    let mut n = 2;
    while dir.join(&candidate).exists() {
        candidate = format!("{name} ({n})");
        n += 1;
    }
    candidate
}

fn bank_index(letter: &str) -> Result<u16, Failure> {
    match letter.as_bytes() {
        [b @ b'A'..=b'J'] => Ok(u16::from(b - b'A')),
        _ => Err(format!("{letter:?} is not a bank").into()),
    }
}

fn pattern_file(pad: u16) -> String {
    format!("PTN{pad:02}.BIN")
}

fn pattern_path(project: u8, slot: PadIndex) -> String {
    format!(
        "ROLAND/SP-404MKII/PROJECT_{project:02}/PTN/PTN{:05}.BIN",
        slot.index() + 1
    )
}

/// The pattern with its notes on bank `from` moved to bank `to` and every other note
/// dropped; also the number of notes dropped.
fn remap(pattern: &Pattern, from: u16, to: u16) -> Result<(Pattern, usize), Failure> {
    let mut dropped = 0;
    let mut kept = Vec::new();
    for (i, event) in pattern.notes().enumerate() {
        let Event::Note {
            tick,
            pad,
            velocity,
            length,
            ..
        } = *event
        else {
            continue;
        };
        if pad.bank() != from {
            dropped += 1;
            continue;
        }
        kept.push(NoteEdit {
            source: Some(i),
            tick,
            // Same pad number, so it exists.
            pad: PadIndex::from_bank_pad(to, pad.pad()).unwrap(),
            velocity,
            length,
            extra: None,
        });
    }
    Ok((pattern.with_notes(&kept)?, dropped))
}

/// Notes of a pattern that come along with bank `bank`, and those that don't.
fn count_notes(pattern: &Pattern, bank: u16) -> (usize, usize) {
    pattern.notes().fold((0, 0), |(own, foreign), e| match e {
        Event::Note { pad, .. } if pad.bank() == bank => (own + 1, foreign),
        _ => (own, foreign + 1),
    })
}

fn read_manifest(folder: &Path) -> Result<Manifest, Failure> {
    let path = folder.join(MANIFEST);
    let bytes = std::fs::read(&path).map_err(io(path.display()))?;
    let manifest: Manifest =
        serde_json::from_slice(&bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    if manifest.format != FORMAT {
        return Err(format!("{} is not a SparkyMK2 bank", path.display()).into());
    }
    if manifest.version > 1 {
        return Err(format!(
            "{} was saved by a newer SparkyMK2 (version {})",
            path.display(),
            manifest.version
        )
        .into());
    }
    bank_index(&manifest.bank)?;
    Ok(manifest)
}

fn folder_bytes(folder: &Path) -> u64 {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

fn read_entry(folder: &Path) -> Result<BankEntry, Failure> {
    let manifest = read_manifest(folder)?;
    let bank = bank_index(&manifest.bank)?;
    let pads = manifest
        .pads
        .iter()
        .filter_map(|p| {
            Some(EntryPad {
                pad: pad_of(&p.pad)?.pad() + 1,
                name: p.name.clone(),
            })
        })
        .collect();
    let patterns = manifest
        .patterns
        .iter()
        .map(|p| {
            let path = folder.join(&p.file);
            let bytes = std::fs::read(&path).map_err(io(path.display()))?;
            let (notes, foreign) = count_notes(&Pattern::parse(&bytes)?, bank);
            Ok(EntryPattern {
                pad: p.pad,
                notes,
                foreign,
            })
        })
        .collect::<Result<_, Failure>>()?;
    Ok(BankEntry {
        name: folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        path: folder.to_string_lossy().into_owned(),
        project: manifest.project,
        bank: manifest.bank,
        tempo: manifest.tempo,
        volume: manifest.volume,
        pads,
        patterns,
        bytes: folder_bytes(folder),
    })
}

fn entry_folder(dir: &str, name: &str) -> Result<PathBuf, Failure> {
    let folder = Path::new(dir).join(clean_name(name)?);
    if !folder.join(MANIFEST).is_file() {
        return Err(format!("there is no bank called {name:?} in {dir}").into());
    }
    Ok(folder)
}

/// Copy an entry's files (not subfolders) into a new folder.
fn copy_entry(from: &Path, to: &Path) -> Result<(), Failure> {
    std::fs::create_dir_all(to).map_err(io(to.display()))?;
    for file in std::fs::read_dir(from)
        .map_err(io(from.display()))?
        .flatten()
    {
        let path = file.path();
        if path.is_file() {
            let dest = to.join(file.file_name());
            std::fs::copy(&path, &dest).map_err(io(dest.display()))?;
        }
    }
    Ok(())
}

fn message(failure: Failure) -> String {
    match failure {
        Failure::Device(e) => e.to_string(),
        Failure::Other(s) => s,
    }
}

/// Run file work off the main thread.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, Failure> + Send + 'static,
) -> CmdResult<T> {
    tauri::async_runtime::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
        .map_err(message)
}

/// Where the library lives unless the user picks another folder.
#[tauri::command]
pub fn bank_library_default_dir(app: AppHandle) -> CmdResult<String> {
    let docs = app
        .path()
        .document_dir()
        .map_err(|e| format!("no Documents folder: {e}"))?;
    Ok(docs
        .join("SparkyMK2")
        .join("Banks")
        .to_string_lossy()
        .into_owned())
}

/// Every entry in the library folder, made if it does not exist yet.
#[tauri::command]
pub async fn bank_library_list(dir: String) -> CmdResult<BankLibrary> {
    blocking(move || {
        let root = Path::new(&dir);
        std::fs::create_dir_all(root).map_err(io(root.display()))?;
        let mut entries = Vec::new();
        let mut skipped = Vec::new();
        for item in std::fs::read_dir(root)
            .map_err(io(root.display()))?
            .flatten()
        {
            let folder = item.path();
            if !folder.join(MANIFEST).is_file() {
                continue;
            }
            match read_entry(&folder) {
                Ok(entry) => entries.push(entry),
                Err(why) => skipped.push(format!(
                    "{}: {}",
                    item.file_name().to_string_lossy(),
                    message(why)
                )),
            }
        }
        entries.sort_by_key(|e| e.name.to_lowercase());
        Ok(BankLibrary {
            dir,
            entries,
            skipped,
        })
    })
    .await
}

/// Save bank `bank` (0 = A) of the current project into the library as `name`.
#[tauri::command]
pub async fn bank_library_save(
    app: AppHandle,
    state: State<'_, AppState>,
    dir: String,
    bank: u16,
    name: String,
) -> CmdResult<BankEntry> {
    with_device(&state, move |dev| {
        if bank >= BANKS {
            return Err(format!("there is no bank {bank}").into());
        }
        let root = Path::new(&dir);
        std::fs::create_dir_all(root).map_err(io(root.display()))?;
        let name = free_name(root, &clean_name(&name)?);
        let project = dev.current_project()? + 1;
        let project_name = dev
            .project_names()?
            .get(usize::from(project) - 1)
            .cloned()
            .unwrap_or_default();
        let settings = dev.project_settings(project - 1)?;
        let bank_settings = settings.bank(usize::from(bank));

        // Written under a hidden name first, so a failed save leaves no half entry.
        let partial = root.join(format!(".{name}.partial"));
        if partial.exists() {
            std::fs::remove_dir_all(&partial).map_err(io(partial.display()))?;
        }
        std::fs::create_dir_all(&partial).map_err(io(partial.display()))?;
        let saved = (|| -> Result<Manifest, Failure> {
            let mut pads = Vec::new();
            let mut patterns = Vec::new();
            let steps = usize::from(PADS_PER_BANK) * 2;
            for i in 0..PADS_PER_BANK {
                let pad = PadIndex::from_bank_pad(bank, i).unwrap();
                emit(&app, &label(pad), usize::from(i), steps);
                if let Some(record) = snapshot(dev, pad)? {
                    let smp = dev.read_file(&pad.sample_path(project))?;
                    let sound = wav::to_bytes(&Sample::from_smp(&smp)?)?;
                    let path = partial.join(&record.file);
                    std::fs::write(&path, sound).map_err(io(path.display()))?;
                    pads.push(record);
                }
            }
            for i in 0..PADS_PER_BANK {
                let slot = PadIndex::from_bank_pad(bank, i).unwrap();
                emit(
                    &app,
                    &format!("pattern {}", label(slot)),
                    usize::from(PADS_PER_BANK + i),
                    steps,
                );
                if !dev.pattern_exists(slot)? {
                    continue;
                }
                let bytes = dev.read_file(&pattern_path(project, slot))?;
                // Refuse a file the loader could not read back.
                Pattern::parse(&bytes)?;
                let file = pattern_file(i + 1);
                let path = partial.join(&file);
                std::fs::write(&path, bytes).map_err(io(path.display()))?;
                patterns.push(SavedPattern { pad: i + 1, file });
            }
            if pads.is_empty() && patterns.is_empty() {
                return Err(format!("bank {} has no samples or patterns", letter(bank)).into());
            }
            let manifest = Manifest {
                format: FORMAT.into(),
                version: 1,
                project: project_name,
                bank: letter(bank).to_string(),
                tempo: bank_settings.tempo,
                volume: bank_settings.volume,
                pads,
                patterns,
            };
            let json = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
            let path = partial.join(MANIFEST);
            std::fs::write(&path, json).map_err(io(path.display()))?;
            Ok(manifest)
        })();
        if let Err(e) = saved {
            let _ = std::fs::remove_dir_all(&partial);
            return Err(e);
        }
        let folder = root.join(&name);
        std::fs::rename(&partial, &folder).map_err(io(folder.display()))?;
        read_entry(&folder)
    })
    .await
}

/// Load entry `name` into bank `bank` (0 = A) of the current project, replacing the whole
/// bank: samples, pad settings, tempo, volume and patterns.
#[tauri::command]
pub async fn bank_library_load(
    app: AppHandle,
    state: State<'_, AppState>,
    dir: String,
    name: String,
    bank: u16,
) -> CmdResult<LoadSummary> {
    with_device(&state, move |dev| {
        if bank >= BANKS {
            return Err(format!("there is no bank {bank}").into());
        }
        // Read and check everything before the unit is touched.
        let folder = entry_folder(&dir, &name)?;
        let manifest = read_manifest(&folder)?;
        let from = bank_index(&manifest.bank)?;
        let mut sounds = Vec::new();
        for saved in &manifest.pads {
            let pad = pad_of(&saved.pad)
                .ok_or_else(|| Failure::Other(format!("{:?} is not a pad", saved.pad)))?;
            let path = folder.join(&saved.file);
            let bytes = std::fs::read(&path).map_err(io(path.display()))?;
            let imported = audio::read_bytes(bytes, "wav")?;
            // Same pad number, so it exists.
            sounds.push((PadIndex::from_bank_pad(bank, pad.pad()).unwrap(), imported, saved));
        }
        let current = dev.current_project()?;
        let project = current + 1;
        let mut patterns = Vec::new();
        let mut dropped_notes = 0;
        let mut dropped_patterns = 0;
        for saved in &manifest.patterns {
            if !(1..=PADS_PER_BANK).contains(&saved.pad) {
                return Err(format!("pattern pad {} is not 1 to 16", saved.pad).into());
            }
            let path = folder.join(&saved.file);
            let bytes = std::fs::read(&path).map_err(io(path.display()))?;
            let (pattern, dropped) = remap(&Pattern::parse(&bytes)?, from, bank)?;
            dropped_notes += dropped;
            if pattern.notes().next().is_none() {
                dropped_patterns += 1;
                continue;
            }
            let slot = PadIndex::from_bank_pad(bank, saved.pad - 1).unwrap();
            patterns.push((slot, pattern_path(project, slot), pattern.to_bytes()?));
        }
        if dev.project_settings(current)?.bank(usize::from(bank)).protected {
            return Err(format!("bank {} is protected", letter(bank)).into());
        }

        dev.init_project(current, InitScope::SamplesBank(bank as u8))?;
        dev.init_project(current, InitScope::PatternsBank(bank as u8))?;
        let steps = sounds.len() + 1;
        for (i, (pad, imported, saved)) in sounds.into_iter().enumerate() {
            emit(&app, &saved.file, i, steps);
            // The saved settings follow, BPM among them, so skip detection.
            store_import(dev, pad, imported, &saved.name, false, 0)?;
            apply(dev, pad, saved)?;
        }
        let bank_param = |kind: &str| {
            params::bank_param(&format!("bank-{kind}-{}", letter(bank).to_ascii_lowercase()))
                .ok_or_else(|| Failure::Other(format!("no bank {kind} setting")))
        };
        let (tempo, _) = bank_param("tempo")?;
        dev.set_param(tempo, Target::Global, i32::from(manifest.tempo))?;
        let (volume, inverted) = bank_param("volume")?;
        let level = i32::from(manifest.volume.min(127));
        dev.set_param(
            volume,
            Target::Global,
            if inverted { 127 - level } else { level },
        )?;
        if !patterns.is_empty() {
            emit(&app, "patterns", steps - 1, steps);
            let files: Vec<(String, Vec<u8>)> = patterns
                .iter()
                .map(|(_, path, bytes)| (path.clone(), bytes.clone()))
                .collect();
            write_all_while_away(dev, current, &files)?;
            for (slot, _, _) in &patterns {
                if !dev.pattern_exists(*slot)? {
                    return Err(format!(
                        "pattern {} was written, but the SP-404MKII does not list it after reloading",
                        label(*slot)
                    )
                    .into());
                }
            }
        }
        Ok(LoadSummary {
            pads: manifest.pads.len(),
            patterns: patterns.len(),
            dropped_notes,
            dropped_patterns,
        })
    })
    .await
}

#[tauri::command]
pub async fn bank_library_rename(dir: String, name: String, to: String) -> CmdResult<BankEntry> {
    blocking(move || {
        let from = entry_folder(&dir, &name)?;
        let to = clean_name(&to)?;
        if to == name {
            return read_entry(&from);
        }
        let dest = Path::new(&dir).join(free_name(Path::new(&dir), &to));
        std::fs::rename(&from, &dest).map_err(io(dest.display()))?;
        read_entry(&dest)
    })
    .await
}

#[tauri::command]
pub async fn bank_library_delete(dir: String, name: String) -> CmdResult<()> {
    blocking(move || {
        let folder = entry_folder(&dir, &name)?;
        std::fs::remove_dir_all(&folder).map_err(io(folder.display()))
    })
    .await
}

/// Files a shared bank may hold: the manifest, 16 sounds and 16 patterns, with room to spare.
const ZIP_MAX_FILES: usize = 64;
/// Largest a shared bank may unpack to: 16 pads of the longest stereo sample, with room.
const ZIP_MAX_BYTES: u64 = 8 << 30;

/// Write entry folder `folder` as a zip at `dest`, its files inside a folder named `name`,
/// so unpacking it outside SparkyMK2 gives the bank's folder too.
fn write_zip(folder: &Path, name: &str, dest: &Path) -> Result<(), Failure> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let partial = dest.with_extension("zip.partial");
    let file = std::fs::File::create(&partial).map_err(io(partial.display()))?;
    let written = (|| -> Result<(), Failure> {
        let mut zip = zip::ZipWriter::new(file);
        let mut files: Vec<_> = std::fs::read_dir(folder)
            .map_err(io(folder.display()))?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        // The manifest first, so it is easy to find in a listing.
        files.sort_by_key(|p| (p.file_name() != Some(MANIFEST.as_ref()), p.clone()));
        for path in files {
            let file_name = path.file_name().unwrap_or_default().to_string_lossy();
            // Sounds are PCM, which deflate barely shrinks, so they are stored as they are.
            let method = if file_name.to_ascii_lowercase().ends_with(".wav") {
                zip::CompressionMethod::Stored
            } else {
                zip::CompressionMethod::Deflated
            };
            let options = SimpleFileOptions::default()
                .compression_method(method)
                .large_file(true);
            zip.start_file(format!("{name}/{file_name}"), options)
                .map_err(|e| format!("zipping {file_name}: {e}"))?;
            let bytes = std::fs::read(&path).map_err(io(path.display()))?;
            zip.write_all(&bytes).map_err(io(dest.display()))?;
        }
        zip.finish().map_err(|e| format!("zipping: {e}"))?;
        Ok(())
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&partial);
        return Err(e);
    }
    std::fs::rename(&partial, dest).map_err(io(dest.display()))
}

/// Unpack a shared bank into a new folder `dest`. Returns the bank's name as the zip
/// gives it: the folder holding its manifest, or the zip's own name.
///
/// Only the files beside the manifest are taken, by their bare names, so nothing in the
/// zip can write outside `dest`.
fn unpack_zip(zip_path: &Path, dest: &Path) -> Result<String, Failure> {
    let file = std::fs::File::open(zip_path).map_err(io(zip_path.display()))?;
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|e| format!("{} is not a zip file: {e}", zip_path.display()))?;
    let names: Vec<String> = zip.file_names().map(str::to_string).collect();
    let manifest = names
        .iter()
        .filter(|n| n.rsplit('/').next() == Some(MANIFEST))
        .min_by_key(|n| n.matches('/').count())
        .ok_or_else(|| {
            format!(
                "{} holds no SparkyMK2 bank ({MANIFEST})",
                zip_path.display()
            )
        })?
        .clone();
    let prefix = &manifest[..manifest.len() - MANIFEST.len()];
    let name = prefix
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            zip_path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Bank".into())
        });
    let mut taken = 0;
    let mut total = 0u64;
    std::fs::create_dir_all(dest).map_err(io(dest.display()))?;
    for i in 0..zip.len() {
        let mut item = zip
            .by_index(i)
            .map_err(|e| format!("reading the zip: {e}"))?;
        let Some(rest) = item.name().strip_prefix(prefix) else {
            continue;
        };
        if item.is_dir() || rest.is_empty() || rest.contains(['/', '\\']) || rest.starts_with('.') {
            continue;
        }
        let rest = rest.to_string();
        taken += 1;
        total += item.size();
        if taken > ZIP_MAX_FILES || total > ZIP_MAX_BYTES {
            return Err(format!("{} is too big to be one bank", zip_path.display()).into());
        }
        let out_path = dest.join(&rest);
        let mut out = std::fs::File::create(&out_path).map_err(io(out_path.display()))?;
        std::io::copy(&mut item, &mut out).map_err(io(out_path.display()))?;
    }
    Ok(name)
}

/// Write entry `name` as one zip file at `to`, to share it.
#[tauri::command]
pub async fn bank_library_export(dir: String, name: String, to: String) -> CmdResult<String> {
    blocking(move || {
        let folder = entry_folder(&dir, &name)?;
        let dest = PathBuf::from(&to);
        write_zip(&folder, &clean_name(&name)?, &dest)?;
        Ok(to)
    })
    .await
}

/// Add a shared bank to the library: a zip as [`bank_library_export`] writes it, or a bank
/// folder (one with a [`MANIFEST`]).
#[tauri::command]
pub async fn bank_library_import(dir: String, from: String) -> CmdResult<BankEntry> {
    blocking(move || {
        let from = Path::new(&from);
        let root = Path::new(&dir);
        std::fs::create_dir_all(root).map_err(io(root.display()))?;
        if from.is_dir() {
            read_entry(from)?;
            let name = from
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Bank".into());
            let dest = root.join(free_name(root, &clean_name(&name)?));
            copy_entry(from, &dest)?;
            return read_entry(&dest);
        }
        // Unpacked under a hidden name and checked before it shows up in the library.
        let partial = root.join(format!(".import-{}.partial", std::process::id()));
        let _ = std::fs::remove_dir_all(&partial);
        let unpacked = unpack_zip(from, &partial).and_then(|name| {
            read_entry(&partial)?;
            Ok(name)
        });
        let name = match unpacked {
            Ok(name) => name,
            Err(e) => {
                let _ = std::fs::remove_dir_all(&partial);
                return Err(e);
            }
        };
        let dest = root.join(free_name(root, &clean_name(&name)?));
        std::fs::rename(&partial, &dest).map_err(io(dest.display()))?;
        read_entry(&dest)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::file_name;
    use sp404_formats::pattern::NewNote;

    fn pad(bank: u16, pad: u16) -> PadIndex {
        PadIndex::from_bank_pad(bank, pad).unwrap()
    }

    #[test]
    fn remap_moves_own_notes_and_drops_the_rest() {
        let mut p = Pattern::new(1, 4).unwrap();
        p.add_note(NewNote::new(pad(2, 0), 0, 120, 100)).unwrap();
        p.add_note(NewNote::new(pad(0, 4), 240, 120, 90)).unwrap();
        p.add_note(NewNote::new(pad(2, 15), 480, 120, 80)).unwrap();
        assert_eq!(count_notes(&p, 2), (2, 1));
        let (moved, dropped) = remap(&p, 2, 7).unwrap();
        assert_eq!(dropped, 1);
        let pads: Vec<_> = moved
            .notes()
            .map(|e| match e {
                Event::Note { pad, velocity, .. } => (*pad, *velocity),
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(pads, [(pad(7, 0), 100), (pad(7, 15), 80)]);
        // Across the A–E / F–J split and back, the file reads the same.
        let (back, _) = remap(&Pattern::parse(&moved.to_bytes().unwrap()).unwrap(), 7, 2).unwrap();
        let (again, _) = remap(&p, 2, 2).unwrap();
        assert_eq!(back.to_bytes().unwrap(), again.to_bytes().unwrap());
    }

    #[test]
    fn names_and_banks() {
        assert_eq!(
            clean_name(" Drums: Late/Night ").unwrap(),
            "Drums- Late-Night"
        );
        assert!(clean_name("  . ").is_err());
        assert_eq!(bank_index("C").unwrap(), 2);
        assert!(bank_index("K").is_err());
        assert!(bank_index("c").is_err());
        assert_eq!(pattern_file(5), "PTN05.BIN");
        assert_eq!(
            pattern_path(9, pad(2, 4)),
            "ROLAND/SP-404MKII/PROJECT_09/PTN/PTN00037.BIN"
        );
    }

    #[test]
    fn a_zip_round_trips_and_keeps_to_its_folder() {
        let base = std::env::temp_dir().join(format!("sparky-banklib-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let entry = base.join("Drums");
        std::fs::create_dir_all(&entry).unwrap();
        std::fs::write(entry.join(MANIFEST), b"{}").unwrap();
        std::fs::write(entry.join("C05 Kick.wav"), [1u8, 2, 3]).unwrap();
        let zip = base.join("Drums.zip");
        write_zip(&entry, "Drums", &zip).unwrap();
        let out = base.join("out");
        assert_eq!(unpack_zip(&zip, &out).unwrap(), "Drums");
        assert_eq!(std::fs::read(out.join("C05 Kick.wav")).unwrap(), [1, 2, 3]);
        assert_eq!(std::fs::read(out.join(MANIFEST)).unwrap(), b"{}");

        // A zip whose names try to leave the folder: only bare names beside the manifest land.
        {
            use std::io::Write;
            let evil = base.join("evil.zip");
            let mut w = zip::ZipWriter::new(std::fs::File::create(&evil).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            for name in [
                "b/bank.json",
                "b/../../escape.txt",
                "b/sub/deep.txt",
                "b/ok.wav",
            ] {
                w.start_file(name, o).unwrap();
                w.write_all(b"x").unwrap();
            }
            w.finish().unwrap();
            let out = base.join("evil-out");
            assert_eq!(unpack_zip(&evil, &out).unwrap(), "b");
            let mut got: Vec<_> = std::fs::read_dir(&out)
                .unwrap()
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .collect();
            got.sort();
            assert_eq!(got, ["bank.json", "ok.wav"]);
            assert!(!base.join("escape.txt").exists());
        }
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_manifest_round_trips() {
        let m = Manifest {
            format: FORMAT.into(),
            version: 1,
            project: "PROJECT_06".into(),
            bank: "C".into(),
            tempo: 9000,
            volume: 120,
            pads: vec![SavedPad {
                pad: "C05".into(),
                file: file_name(pad(2, 4), "Kick"),
                name: "Kick".into(),
                params: Default::default(),
                chop_points: vec![],
            }],
            patterns: vec![SavedPattern {
                pad: 1,
                file: pattern_file(1),
            }],
        };
        let dir = std::env::temp_dir().join(format!("sparky-banklib-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(MANIFEST), serde_json::to_vec(&m).unwrap()).unwrap();
        let back = read_manifest(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(back.bank, "C");
        assert_eq!(back.pads[0].file, "C05 Kick.wav");
        assert_eq!(back.patterns[0].file, "PTN01.BIN");
    }
}
