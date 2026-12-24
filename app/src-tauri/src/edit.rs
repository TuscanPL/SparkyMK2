//! Commands that change the device. Each one reads the changed state back, so the
//! frontend shows what the device holds rather than what it asked for.

use std::path::Path;

use serde::{Deserialize, Serialize};
use sp404_device::{Device, screens};
use sp404_dsp::TempoRange;
use sp404_formats::chain::{CHAINS, Chain};
use sp404_formats::pattern::{NoteEdit, NoteExtra, PPQ};
use sp404_formats::{Pattern, Sample, audio, smp};
use sp404_proto::PadIndex;
use sp404_proto::control::{InitScope, MoveMode, PadOp};
use sp404_proto::params::{self, Scope, Target};
use tauri::State;

use crate::AppState;
use crate::commands::{
    CmdResult, Failure, PadState, StatusDto, pad_index, read_pad, read_status, with_device,
};

const MODE_FLAGS: u8 = 0x70;
const ONE_SHOT: i32 = 0x20;
const GATE: u8 = 0x6A;
const LOOP: u8 = 0x6B;
/// Cleared by the official app when One Shot is turned on; meaning unknown.
const CLEARED_BY_ONE_SHOT: u8 = 0x72;
const BPM: u8 = 0x6F;
const BPM_RANGE: std::ops::RangeInclusive<i32> = 4000..=20000;
const CHOP_POINTS: u8 = 16;
/// Longest sample name the pad block holds.
const SAMPLE_NAME_LEN: usize = 23;
/// Longest project name: 32 bytes with a terminating byte.
const PROJECT_NAME_LEN: usize = 31;

pub(crate) fn letter(bank: u16) -> char {
    (b'A' + bank as u8) as char
}

/// Refuse to change a pad in a protected bank, as the official app does.
pub(crate) fn check_unprotected(dev: &Device, pad: PadIndex) -> Result<(), Failure> {
    let project = dev.current_project()?;
    if dev
        .project_settings(project)?
        .bank(usize::from(pad.bank()))
        .protected
    {
        return Err(format!("bank {} is protected", letter(pad.bank())).into());
    }
    Ok(())
}

fn printable(name: &str, max: usize) -> Result<String, Failure> {
    let name = name.trim();
    if name.is_empty() {
        return Err("the name is empty".to_string().into());
    }
    if let Some(c) = name.chars().find(|c| !(' '..='~').contains(c)) {
        return Err(format!("{c:?} can't be used in a name on the SP-404MKII").into());
    }
    Ok(name.chars().take(max).collect())
}

/// Frames of a pad's sample, or an error for an empty pad.
fn sample_frames(state: &PadState, pad: PadIndex) -> Result<u32, Failure> {
    state
        .detail
        .sample
        .as_ref()
        .map(|s| s.frames)
        .ok_or_else(|| format!("{pad} is empty").into())
}

#[tauri::command]
pub async fn set_pad_param(
    state: State<'_, AppState>,
    pad: u16,
    name: String,
    value: i32,
) -> CmdResult<PadState> {
    with_device(&state, move |dev| {
        let pad = pad_index(pad)?;
        let info = params::by_name(&name)
            .filter(|p| p.scope == Scope::Pad)
            .ok_or_else(|| format!("unknown pad parameter {name:?}"))?;
        if !(info.min..=info.max).contains(&value) {
            return Err(format!("{} must be in {}..{}", info.name, info.min, info.max).into());
        }
        check_unprotected(dev, pad)?;
        let before = read_pad(dev, pad)?;
        if matches!(info.name, "start" | "end" | "loop-top") {
            let frames = sample_frames(&before, pad)?;
            if value as u32 > frames {
                return Err(format!("{} is beyond the sample's {frames} frames", info.name).into());
            }
        }
        let target = Target::Pad(pad);
        dev.set_param(info.id, target, value)?;
        let old_flags = before
            .detail
            .params
            .iter()
            .find(|p| p.name == "mode-flags")
            .map_or(0, |p| p.value);
        if info.id == MODE_FLAGS && value & ONE_SHOT != 0 && old_flags & ONE_SHOT == 0 {
            for id in [GATE, LOOP, CLEARED_BY_ONE_SHOT] {
                dev.set_param(id, target, 0)?;
            }
        }
        read_pad(dev, pad)
    })
    .await
}

/// Replace a pad's chop points. Points are sorted, ones beyond the sample are dropped, and
/// a non-empty set always starts with a chop at frame 0, as chops made on the device do.
#[tauri::command]
pub async fn set_chop_points(
    state: State<'_, AppState>,
    pad: u16,
    points: Vec<u32>,
) -> CmdResult<PadState> {
    with_device(&state, move |dev| {
        let pad = pad_index(pad)?;
        check_unprotected(dev, pad)?;
        let frames = sample_frames(&read_pad(dev, pad)?, pad)?;
        let mut points: Vec<u32> = points.into_iter().filter(|&p| p < frames).collect();
        if !points.is_empty() {
            points.push(0);
        }
        points.sort_unstable();
        points.dedup();
        if points.len() > usize::from(CHOP_POINTS) {
            return Err(format!("a pad holds at most {CHOP_POINTS} chop points").into());
        }
        dev.set_chop_points(pad, &points)?;
        read_pad(dev, pad)
    })
    .await
}

#[tauri::command]
pub async fn rename_sample(
    state: State<'_, AppState>,
    pad: u16,
    name: String,
) -> CmdResult<PadState> {
    with_device(&state, move |dev| {
        let pad = pad_index(pad)?;
        let name = printable(&name, SAMPLE_NAME_LEN)?;
        check_unprotected(dev, pad)?;
        sample_frames(&read_pad(dev, pad)?, pad)?;
        dev.set_sample_name(pad, &name)?;
        read_pad(dev, pad)
    })
    .await
}

/// Truncate, normalize or delete a pad's sample.
#[tauri::command]
pub async fn pad_operation(
    state: State<'_, AppState>,
    pad: u16,
    operation: String,
) -> CmdResult<PadState> {
    with_device(&state, move |dev| {
        let pad = pad_index(pad)?;
        let op = match operation.as_str() {
            "truncate" => PadOp::Truncate,
            "normalize" => PadOp::Normalize,
            "delete" => PadOp::Delete,
            other => return Err(format!("unknown pad operation {other:?}").into()),
        };
        check_unprotected(dev, pad)?;
        sample_frames(&read_pad(dev, pad)?, pad)?;
        dev.pad_op(op, pad)?;
        read_pad(dev, pad)
    })
    .await
}

/// Move a sample to another pad, replacing what is there, or swap the two pads.
#[tauri::command]
pub async fn move_sample(
    state: State<'_, AppState>,
    from: u16,
    to: u16,
    exchange: bool,
) -> CmdResult<()> {
    with_device(&state, move |dev| {
        let (from, to) = (pad_index(from)?, pad_index(to)?);
        if from == to {
            return Ok(());
        }
        check_unprotected(dev, from)?;
        check_unprotected(dev, to)?;
        sample_frames(&read_pad(dev, from)?, from)?;
        let mode = if exchange {
            MoveMode::Exchange
        } else {
            MoveMode::Overwrite
        };
        Ok(dev.move_sample(from, to, mode)?)
    })
    .await
}

/// Set one BPM on many pads. Empty pads and pads in protected banks are left alone.
/// Answers how many pads were set.
#[tauri::command]
pub async fn set_bpm_on_pads(
    state: State<'_, AppState>,
    pads: Vec<u16>,
    value: i32,
) -> CmdResult<usize> {
    with_device(&state, move |dev| {
        if !BPM_RANGE.contains(&value) {
            return Err(format!(
                "BPM must be in {}..{}",
                BPM_RANGE.start() / 100,
                BPM_RANGE.end() / 100
            )
            .into());
        }
        let settings = dev.project_settings(dev.current_project()?)?;
        let mut set = 0;
        for pad in pads {
            let pad = pad_index(pad)?;
            if settings.bank(usize::from(pad.bank())).protected || !dev.pad_block(pad)?.has_sample()
            {
                continue;
            }
            dev.set_param(BPM, Target::Pad(pad), value)?;
            set += 1;
        }
        Ok(set)
    })
    .await
}

/// Swap two whole banks: the samples pad by pad (A1 with D1, A2 with D2 and so on), then
/// the bank tempo and volume, so a kit keeps the tempo it was made at. Protection stays with
/// the bank (both are unprotected anyway), and patterns are not touched. Returns the status
/// with the new bank settings.
#[tauri::command]
pub async fn swap_banks(state: State<'_, AppState>, a: u16, b: u16) -> CmdResult<StatusDto> {
    with_device(&state, move |dev| {
        if a == b {
            return read_status(dev);
        }
        let settings = dev.project_settings(dev.current_project()?)?;
        for bank in [a, b] {
            if bank >= sp404_proto::pad::BANKS {
                return Err(format!("there is no bank {bank}").into());
            }
            if settings.bank(usize::from(bank)).protected {
                return Err(format!("bank {} is protected", letter(bank)).into());
            }
        }
        for i in 0..sp404_proto::pad::PADS_PER_BANK {
            // Both banks were checked above, so every pad in them exists.
            let pa = PadIndex::from_bank_pad(a, i).unwrap();
            let pb = PadIndex::from_bank_pad(b, i).unwrap();
            let has_a = dev.pad_block(pa)?.has_sample();
            let has_b = dev.pad_block(pb)?.has_sample();
            match (has_a, has_b) {
                (true, true) => dev.move_sample(pa, pb, MoveMode::Exchange)?,
                (true, false) => dev.move_sample(pa, pb, MoveMode::Overwrite)?,
                (false, true) => dev.move_sample(pb, pa, MoveMode::Overwrite)?,
                (false, false) => {}
            }
        }
        let (sa, sb) = (settings.bank(usize::from(a)), settings.bank(usize::from(b)));
        // Bank letters were checked above, so both names are known parameters.
        let bank_param = |kind: &str, bank: u16| {
            params::bank_param(&format!("{kind}-{}", letter(bank))).unwrap()
        };
        for (bank, from) in [(a, &sb), (b, &sa)] {
            let (tempo, _) = bank_param("bank-tempo", bank);
            dev.set_param(tempo, Target::Global, i32::from(from.tempo))?;
            let (volume, inverted) = bank_param("bank-volume", bank);
            let level = i32::from(from.volume);
            let stored = if inverted { 127 - level } else { level };
            dev.set_param(volume, Target::Global, stored)?;
        }
        read_status(dev)
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    state: PadState,
    source_rate: u32,
    source_channels: usize,
    /// BPM × 100, when detection was asked for and found a tempo.
    detected_bpm: Option<i32>,
}

/// Import an audio file onto a pad of the current project, optionally detecting its tempo
/// (the app's Auto Detect BPM). `bpm_range` is the device's detect range preset.
#[tauri::command]
pub async fn import_audio(
    state: State<'_, AppState>,
    pad: u16,
    path: String,
    detect_bpm: bool,
    bpm_range: u8,
) -> CmdResult<ImportResult> {
    with_device(&state, move |dev| {
        let pad = pad_index(pad)?;
        let path = Path::new(&path);
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if !audio::EXTENSIONS.contains(&ext.as_str()) {
            return Err(format!(
                "{} isn't a supported audio file (WAV, AIFF, FLAC or MP3)",
                path.file_name()
                    .map_or_else(Default::default, |n| n.to_string_lossy())
            )
            .into());
        }
        check_unprotected(dev, pad)?;
        let imported = audio::read(path)?;
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        store_import(dev, pad, imported, &stem, detect_bpm, bpm_range)
    })
    .await
}

/// Import a sound already on the device (an SD card file) straight onto a pad, without
/// a round trip through the computer's disk.
#[tauri::command]
pub async fn import_from_device(
    state: State<'_, AppState>,
    pad: u16,
    volume: String,
    remote: String,
    detect_bpm: bool,
    bpm_range: u8,
) -> CmdResult<ImportResult> {
    with_device(&state, move |dev| {
        let pad = pad_index(pad)?;
        let name = remote.rsplit('/').next().unwrap_or(&remote).to_string();
        let (stem, ext) = match name.rsplit_once('.') {
            Some((stem, ext)) => (stem.to_string(), ext.to_ascii_lowercase()),
            None => (name.clone(), String::new()),
        };
        if !audio::EXTENSIONS.contains(&ext.as_str()) {
            return Err(
                format!("{name} isn't a supported audio file (WAV, AIFF, FLAC or MP3)").into(),
            );
        }
        check_unprotected(dev, pad)?;
        let bytes = dev.read_file(&crate::files::qualify(&volume, &remote)?)?;
        let imported = audio::read_bytes(bytes, &ext)?;
        store_import(dev, pad, imported, &stem, detect_bpm, bpm_range)
    })
    .await
}

/// Write a decoded sound to a pad and, if asked, detect and store its tempo.
pub(crate) fn store_import(
    dev: &sp404_device::Device,
    pad: PadIndex,
    imported: audio::Imported,
    stem: &str,
    detect_bpm: bool,
    bpm_range: u8,
) -> Result<ImportResult, Failure> {
    // Keep the printable part of the file name; the device accepts ASCII only.
    let name: String = stem
        .chars()
        .filter(|c| (' '..='~').contains(c))
        .take(SAMPLE_NAME_LEN)
        .collect();
    let name = if name.trim().is_empty() {
        "Sample".to_string()
    } else {
        name
    };
    let project = dev.current_project()? + 1;
    dev.import_smp(project, pad, &imported.sample.to_smp(), &name)?;
    let detected_bpm = if detect_bpm {
        let detected = detect_tempo(&imported.sample, bpm_range);
        if let Some(bpm) = detected {
            dev.set_param(BPM, Target::Pad(pad), bpm)?;
        }
        detected
    } else {
        None
    };
    Ok(ImportResult {
        state: read_pad(dev, pad)?,
        source_rate: imported.source_rate,
        source_channels: imported.source_channels,
        detected_bpm,
    })
}

fn detect_tempo(sample: &Sample, preset: u8) -> Option<i32> {
    let mono = sp404_dsp::mono_from_i16(&sample.samples, usize::from(sample.channels.max(1)));
    sp404_dsp::tempo::detect(&mono, smp::SAMPLE_RATE, TempoRange::device_preset(preset))
        .map(|t| (t.bpm_x100() as i32).clamp(*BPM_RANGE.start(), *BPM_RANGE.end()))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BpmResult {
    state: PadState,
    /// BPM × 100 that was stored, or none if no tempo was found.
    bpm: Option<i32>,
}

/// Analyze BPM (`detect`, whole sample) or Set BPM by St/End (`length`), storing the result.
#[tauri::command]
pub async fn analyze_bpm(
    state: State<'_, AppState>,
    pad: u16,
    mode: String,
    bpm_range: u8,
) -> CmdResult<BpmResult> {
    with_device(&state, move |dev| {
        let pad = pad_index(pad)?;
        check_unprotected(dev, pad)?;
        let before = read_pad(dev, pad)?;
        let sample = before
            .detail
            .sample
            .as_ref()
            .ok_or_else(|| format!("{pad} is empty"))?;
        let bpm = match mode.as_str() {
            "detect" => {
                let project = dev.current_project()? + 1;
                let audio = Sample::from_smp(&dev.read_file(&pad.sample_path(project))?)?;
                detect_tempo(&audio, bpm_range)
            }
            "length" => {
                let current = before.pad.bpm.max(0) as u32;
                sp404_dsp::tempo::bpm_from_length(sample.end.saturating_sub(sample.start), current)
                    .map(|b| (b as i32).clamp(*BPM_RANGE.start(), *BPM_RANGE.end()))
            }
            other => return Err(format!("unknown BPM mode {other:?}").into()),
        };
        if let Some(value) = bpm {
            dev.set_param(BPM, Target::Pad(pad), value)?;
        }
        Ok(BpmResult {
            state: read_pad(dev, pad)?,
            bpm,
        })
    })
    .await
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyResult {
    /// "F min".
    name: String,
    /// "4A".
    camelot: String,
    confidence: f32,
}

/// Estimate the key of what a pad plays, between Start and End. Nothing is stored: the
/// device keeps no key (its `89` parameter is accepted and dropped on firmware 5.52).
#[tauri::command]
pub async fn detect_key(state: State<'_, AppState>, pad: u16) -> CmdResult<Option<KeyResult>> {
    with_device(&state, move |dev| {
        let pad = pad_index(pad)?;
        let block = dev.pad_block(pad)?;
        if !block.has_sample() {
            return Err(format!("{pad} is empty").into());
        }
        let project = dev.current_project()? + 1;
        let audio = Sample::from_smp(&dev.read_file(&pad.sample_path(project))?)?;
        let channels = usize::from(audio.channels.max(1));
        let (start, end) = block.start_end_bytes();
        let at = |offset: u32| {
            let i = (offset.saturating_sub(smp::HEADER_LEN as u32) as usize / 2)
                .min(audio.samples.len());
            i - i % channels
        };
        let region = &audio.samples[at(start)..at(end).max(at(start))];
        let mono = sp404_dsp::mono_from_i16(region, channels);
        Ok(
            sp404_dsp::key::detect(&mono, smp::SAMPLE_RATE).map(|k| KeyResult {
                name: k.name(),
                camelot: k.camelot(),
                confidence: k.confidence,
            }),
        )
    })
    .await
}

/// Project and bank settings: `project-tempo`, `tempo-select`, and `bank-tempo-a`,
/// `bank-volume-a` or `bank-protect-a` through `…-j`.
#[tauri::command]
pub async fn set_global_param(
    state: State<'_, AppState>,
    name: String,
    value: i32,
) -> CmdResult<StatusDto> {
    with_device(&state, move |dev| {
        let (id, stored, range) = if let Some((id, inverted)) = params::bank_param(&name) {
            let range = if name.starts_with("bank-tempo") {
                BPM_RANGE
            } else if name.starts_with("bank-volume") {
                0..=127
            } else {
                0..=1
            };
            (id, if inverted { 127 - value } else { value }, range)
        } else {
            let info = params::by_name(&name)
                .filter(|p| matches!(p.name, "project-tempo" | "tempo-select"))
                .ok_or_else(|| format!("unknown setting {name:?}"))?;
            (info.id, value, info.min..=info.max)
        };
        if !range.contains(&value) {
            return Err(format!("{name} must be in {}..{}", range.start(), range.end()).into());
        }
        dev.set_param(id, Target::Global, stored)?;
        read_status(dev)
    })
    .await
}

/// Rename a project (1-based). Returns the 16 project names.
#[tauri::command]
pub async fn rename_project(
    state: State<'_, AppState>,
    project: u8,
    name: String,
) -> CmdResult<Vec<String>> {
    with_device(&state, move |dev| {
        if !(1..=16).contains(&project) {
            return Err(format!("no project {project}").into());
        }
        let name = printable(&name, PROJECT_NAME_LEN)?;
        dev.set_project_name(project - 1, &name)?;
        Ok(dev.project_names()?)
    })
    .await
}

/// Clear parts of a project (1-based), which must be the current one: the device's Init
/// only acts on that. Settings can only go with samples and patterns, through Init's "All",
/// which also deletes `PADCONF.BIN` and with it the name. Display images have no Init of
/// their own: clearing them deletes their files. Any the caller keeps are put back if
/// "All" took them.
#[tauri::command]
pub async fn clear_project(
    state: State<'_, AppState>,
    project: u8,
    samples: bool,
    patterns: bool,
    settings: bool,
    screen_images: bool,
    bank: Option<u8>,
) -> CmdResult<StatusDto> {
    with_device(&state, move |dev| {
        if !(1..=16).contains(&project) {
            return Err(format!("no project {project}").into());
        }
        let index = project - 1;
        // One bank: the device's Samples Bank and Patterns Bank inits. Settings and screen
        // images belong to the whole project, so they are not part of a bank clear.
        if let Some(bank) = bank {
            if bank > 9 {
                return Err(format!("no bank {bank}").into());
            }
            if settings || screen_images {
                return Err(
                    "settings and screen images belong to the whole project, not one bank"
                        .to_string()
                        .into(),
                );
            }
            if samples {
                dev.init_project(index, InitScope::SamplesBank(bank))?;
            }
            if patterns {
                dev.init_project(index, InitScope::PatternsBank(bank))?;
            }
            return read_status(dev);
        }
        let kept = if settings && !screen_images {
            screens::slots()
                .map(|slot| Ok((slot, dev.read_screen(project, slot)?)))
                .collect::<Result<Vec<_>, Failure>>()?
        } else {
            Vec::new()
        };
        if settings {
            dev.init_project(index, InitScope::All)?;
        } else {
            if samples {
                dev.init_project(index, InitScope::AllSamples)?;
            }
            if patterns {
                dev.init_project(index, InitScope::AllPatterns)?;
            }
        }
        if screen_images {
            for slot in screens::slots() {
                let path = screens::screen_path(project, slot)?;
                if dev.stat(&path)?.is_some() {
                    dev.unlink(&path)?;
                }
            }
        }
        for (slot, bmp) in kept {
            if let Some(bmp) = bmp
                && dev.read_screen(project, slot)?.as_deref() != Some(bmp.as_slice())
            {
                dev.write_screen(project, slot, &bmp)?;
            }
        }
        read_status(dev)
    })
    .await
}

/// A note as the pattern editor sends it.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PatternNoteIn {
    tick: u32,
    /// Pad index, 0–159.
    pad: u16,
    velocity: u8,
    length: u16,
    pitch: u8,
    off_velocity: u8,
    flags: u8,
}

/// The project the unit is switched to while a pattern file is written: any other
/// project works, since only the switch back makes the unit read the new file.
fn stand_in(project: u8) -> u8 {
    if project == 0 { 1 } else { project - 1 }
}

/// Write a file of the `current` project's `PTN` folder while another project is selected,
/// then select it again: the unit reads those files only when it opens a project.
fn write_while_away(dev: &Device, current: u8, path: &str, bytes: &[u8]) -> Result<(), Failure> {
    write_all_while_away(dev, current, &[(path.to_string(), bytes.to_vec())])
}

/// [`write_while_away`] for several files, with one project switch for all of them.
pub(crate) fn write_all_while_away(
    dev: &Device,
    current: u8,
    files: &[(String, Vec<u8>)],
) -> Result<(), Failure> {
    dev.select_project(stand_in(current))?;
    let written = (|| -> Result<(), Failure> {
        for (path, bytes) in files {
            if let Some((folder, _)) = path.rsplit_once('/')
                && dev.stat(folder)?.is_none()
            {
                dev.mkdir(folder)?;
            }
            dev.write_file(path, bytes)?;
            if dev.read_file(path)? != *bytes {
                return Err(format!("{path} reads back different from what was written").into());
            }
        }
        Ok(())
    })();
    // Back to the project even when the write failed.
    let back = dev.select_project(current);
    written?;
    Ok(back?)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChainDto {
    repeat: String,
    current: i8,
    /// Pattern slots in play order, 0 = A1.
    steps: Vec<u8>,
}

fn chain_path(project: u8, index: u8) -> String {
    format!("ROLAND/SP-404MKII/PROJECT_{project:02}/PTN/PATTERNCHAIN_{index:02}.CHN")
}

/// The current project's 16 pattern chains; `None` where there is none.
#[tauri::command]
pub async fn chains(state: State<'_, AppState>) -> CmdResult<Vec<Option<ChainDto>>> {
    with_device(&state, |dev| {
        let project = dev.current_project()? + 1;
        (0..CHAINS)
            .map(|index| {
                let path = chain_path(project, index);
                if dev.stat(&path)?.is_none() {
                    return Ok(None);
                }
                let chain = Chain::parse(&dev.read_file(&path)?)?;
                // The unit leaves a file with no patterns where a chain was cleared.
                if chain.steps.is_empty() {
                    return Ok(None);
                }
                Ok(Some(ChainDto {
                    repeat: chain.repeat,
                    current: chain.current,
                    steps: chain.steps,
                }))
            })
            .collect()
    })
    .await
}

/// Write chain `index` (from 0) of `project` (1-based, must be current) and make the unit
/// load it. No steps deletes the chain.
#[tauri::command]
pub async fn chain_save(
    state: State<'_, AppState>,
    project: u8,
    index: u8,
    repeat: String,
    steps: Vec<u8>,
) -> CmdResult<()> {
    with_device(&state, move |dev| {
        let current = dev.current_project()?;
        if current + 1 != project {
            return Err(format!(
                "the chain belongs to project {project}, but project {} is current now",
                current + 1
            )
            .into());
        }
        if index >= CHAINS {
            return Err(format!("there is no chain {}", index + 1).into());
        }
        for &step in &steps {
            let slot = pad_index(step.into())?;
            if !dev.pattern_exists(slot)? {
                return Err(format!("the chain uses pattern {slot}, which is empty").into());
            }
        }
        let path = chain_path(project, index);
        let old = match dev.stat(&path)? {
            Some(_) => Some(dev.read_file(&path)?),
            None => None,
        };
        let old_chain = old.as_deref().and_then(|b| Chain::parse(b).ok());
        let chain = if steps.is_empty() {
            // Deleting the file is not enough: the unit keeps the chain it holds and
            // writes it back, so it gets the empty chain it writes itself.
            if old.is_none() || old_chain.is_some_and(|c| c.steps.is_empty()) {
                return Ok(());
            }
            Chain::cleared()
        } else {
            let cursor = old_chain.map_or(0, |c| c.current);
            Chain {
                repeat,
                // The unit's cursor stays put if the chain is still long enough for it.
                current: match usize::try_from(cursor) {
                    Ok(at) if at < steps.len() => cursor,
                    _ => 0,
                },
                steps,
            }
        };
        let bytes = chain.to_bytes()?;
        if old.as_deref() == Some(bytes.as_slice()) {
            return Ok(());
        }
        write_while_away(dev, current, &path, &bytes)
    })
    .await
}

/// Write a pattern from the editor to `slot` of `project` (1-based), which must be the
/// current project, and make the unit load it.
///
/// An existing file is rewritten with [`Pattern::with_shape`] and [`Pattern::with_notes`],
/// so whatever the editor does not show (controls, markers, pitches, off velocities)
/// stays. The unit only reads pattern files when a project is selected, and reselecting
/// the current project drops edits made on the unit that were not saved, so the file is
/// written while another project is current and the unit then switches back, which keeps
/// them (docs/re/04-patterns.md, "Loading a written pattern onto the unit").
#[tauri::command]
pub async fn pattern_save(
    state: State<'_, AppState>,
    project: u8,
    slot: u16,
    length_ticks: u32,
    beats_per_bar: u8,
    notes: Vec<PatternNoteIn>,
) -> CmdResult<()> {
    with_device(&state, move |dev| {
        let slot = pad_index(slot)?;
        let current = dev.current_project()?;
        if current + 1 != project {
            return Err(format!(
                "the pattern belongs to project {project}, but project {} is current now",
                current + 1
            )
            .into());
        }
        let bar = u32::from(beats_per_bar) * u32::from(PPQ);
        let bars = (bar > 0 && length_ticks % bar == 0)
            .then(|| u8::try_from(length_ticks / bar).ok())
            .flatten()
            .filter(|&b| b > 0)
            .ok_or_else(|| format!("{length_ticks} ticks is not 1 to 255 whole bars"))?;

        let folder = format!("ROLAND/SP-404MKII/PROJECT_{project:02}/PTN");
        let path = format!("{folder}/PTN{:05}.BIN", slot.index() + 1);
        let old = match dev.stat(&path)? {
            Some(_) => Some(dev.read_file(&path)?),
            None => None,
        };
        let base = match &old {
            Some(bytes) => Pattern::parse(bytes)?.with_shape(bars, beats_per_bar)?,
            None => Pattern::new(bars, beats_per_bar)?,
        };
        let edits = notes
            .iter()
            .map(|n| {
                Ok(NoteEdit {
                    source: None,
                    tick: n.tick,
                    pad: pad_index(n.pad)?,
                    velocity: n.velocity,
                    length: n.length,
                    extra: Some(NoteExtra {
                        pitch: n.pitch,
                        off_velocity: n.off_velocity,
                        flags: n.flags,
                    }),
                })
            })
            .collect::<Result<Vec<_>, Failure>>()?;
        let bytes = base.with_notes(&edits)?.to_bytes()?;
        if old.as_deref() == Some(bytes.as_slice()) && dev.pattern_exists(slot)? {
            return Ok(());
        }

        write_while_away(dev, current, &path, &bytes)?;
        if !dev.pattern_exists(slot)? {
            return Err(format!(
                "pattern {slot} was written, but the SP-404MKII does not list it after reloading"
            )
            .into());
        }
        Ok(())
    })
    .await
}
