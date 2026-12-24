//! Pattern files from a real card: byte-exact rewrite and the SMF round trip.
//!
//! `tests/data` holds three small patterns from the maintainer's own card: one recorded
//! on the unit with a marker record and an erased note, one recorded and then edited
//! (fillers left over from earlier takes, end past the last bar), and one from the
//! project whose patterns look imported. `card_backup_round_trips` runs over a whole
//! card backup when one is present (`SP404_BACKUP_DIR`, default
//! `~/Documents/sp404-backups/2026-09-14`) and skips otherwise.

use std::fs;
use std::path::{Path, PathBuf};

use sp404_formats::Pattern;
use sp404_formats::pattern::{Event, NoteEdit};
use sp404_formats::smf::{self, ImportOptions};

const FIXTURES: [&str; 3] = [
    "recorded-marker.BIN",
    "recorded-edited.BIN",
    "imported-style.BIN",
];

/// The note fields an SMF carries: everything but byte 2's unknown flags.
fn notes(p: &Pattern) -> Vec<(u32, u16, u8, u8, u8, u16)> {
    p.events
        .iter()
        .filter_map(|e| match *e {
            Event::Note {
                tick,
                pad,
                pitch,
                velocity,
                off_velocity,
                length,
                ..
            } => Some((tick, pad.index(), pitch, velocity, off_velocity, length)),
            _ => None,
        })
        .collect()
}

/// `None` if `bytes` round-trips, else where it first differs.
fn rewrite_mismatch(bytes: &[u8]) -> Option<String> {
    let pattern = match Pattern::parse(bytes) {
        Ok(p) => p,
        Err(e) => return Some(format!("parse: {e}")),
    };
    let out = match pattern.to_bytes() {
        Ok(b) => b,
        Err(e) => return Some(format!("write: {e}")),
    };
    if out == bytes {
        // An editor handing every note back unchanged must not change the file either,
        // with or without note ids.
        for ids in [false, true] {
            let edits: Vec<NoteEdit> = pattern
                .notes()
                .enumerate()
                .map(|(i, e)| match *e {
                    Event::Note {
                        tick,
                        pad,
                        velocity,
                        length,
                        ..
                    } => NoteEdit {
                        source: ids.then_some(i),
                        tick,
                        pad,
                        velocity,
                        length,
                        extra: None,
                    },
                    _ => unreachable!(),
                })
                .collect();
            match pattern.with_notes(&edits).and_then(|p| p.to_bytes()) {
                Ok(b) if b == bytes => {}
                Ok(_) => return Some(format!("identity edit (ids: {ids}) changed the file")),
                Err(e) => return Some(format!("identity edit (ids: {ids}): {e}")),
            }
        }
        return None;
    }
    let at = out
        .iter()
        .zip(bytes)
        .position(|(a, b)| a != b)
        .unwrap_or(out.len().min(bytes.len()));
    let record = at / 8 * 8;
    let show = |b: &[u8]| {
        b.get(record..(record + 8).min(b.len()))
            .map(|r| format!("{r:02X?}"))
            .unwrap_or_default()
    };
    Some(format!(
        "{} bytes in, {} out; first difference at byte {at}: file {} vs written {}",
        bytes.len(),
        out.len(),
        show(bytes),
        show(&out)
    ))
}

/// `None` if pattern → SMF → pattern keeps the notes, the bars and the time signature.
fn midi_mismatch(bytes: &[u8]) -> Option<String> {
    let pattern = Pattern::parse(bytes).ok()?;
    let smf = smf::from_pattern(&pattern, 9000);
    let options = ImportOptions {
        controls: true,
        ..ImportOptions::default()
    };
    let back = match smf::to_pattern(&smf, options) {
        Ok(b) => b,
        Err(e) => return Some(format!("import: {e}")),
    };
    let trailer = pattern.trailer?;
    let (want, got) = (notes(&pattern), notes(&back.pattern));
    if want != got {
        let i = want.iter().zip(&got).position(|(a, b)| a != b);
        return Some(format!(
            "{} notes in, {} out; first difference {:?}",
            want.len(),
            got.len(),
            i.map(|i| (want[i], got[i]))
        ));
    }
    let bars_in_length = pattern
        .length
        .div_ceil(u32::from(trailer.beats_per_bar()) * 480) as u8;
    let back_trailer = back.pattern.trailer.unwrap();
    if back_trailer.bars != bars_in_length
        || back_trailer.beats_per_bar() != trailer.beats_per_bar()
        || back.bank_tempo != 9000
    {
        return Some(format!("trailer {trailer:?} came back as {back_trailer:?}"));
    }
    None
}

fn fixture(name: &str) -> Vec<u8> {
    fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data")
            .join(name),
    )
    .unwrap()
}

#[test]
fn fixtures_round_trip() {
    for name in FIXTURES {
        let bytes = fixture(name);
        assert_eq!(rewrite_mismatch(&bytes), None, "{name}");
        assert_eq!(midi_mismatch(&bytes), None, "{name}");
    }
}

#[test]
fn fixtures_hold_what_the_parser_must_keep() {
    let recorded = Pattern::parse(&fixture("recorded-marker.BIN")).unwrap();
    let no_ops: Vec<[u8; 7]> = recorded
        .events
        .iter()
        .filter_map(|e| match *e {
            Event::NoOp { bytes, .. } => Some(bytes),
            _ => None,
        })
        .collect();
    assert_eq!(
        no_ops,
        [
            [0x80, 0, 0x8D, 0x7F, 0x40, 0x77, 0], // erased note
            [0x80, 0, 0, 0, 0, 0, 0xFF],          // marker
        ]
    );
    // The marker splits the 255-tick filler grid: a fresh layout would differ.
    let mut fresh = recorded.clone();
    fresh.fillers.clear();
    assert_ne!(fresh.to_bytes().unwrap(), fixture("recorded-marker.BIN"));

    let edited = Pattern::parse(&fixture("recorded-edited.BIN")).unwrap();
    let trailer = edited.trailer.unwrap();
    assert_eq!((trailer.bars, edited.length), (4, 7909));
    assert_eq!(trailer.bytes_5_6, [0x80, 4]);

    let imported = Pattern::parse(&fixture("imported-style.BIN")).unwrap();
    assert_eq!(imported.trailer.unwrap().bytes_5_6, [0x00, 0x01]);
}

fn pattern_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            pattern_files(&path, out);
        } else if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("PTN") && n.ends_with(".BIN"))
        {
            out.push(path);
        }
    }
}

#[test]
fn card_backup_round_trips() {
    let dir = std::env::var_os("SP404_BACKUP_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .map(|h| PathBuf::from(h).join("Documents/sp404-backups/2026-09-14"))
        });
    let Some(dir) = dir.filter(|d| d.is_dir()) else {
        eprintln!("no card backup found; skipping");
        return;
    };
    let mut files = Vec::new();
    pattern_files(&dir, &mut files);
    files.sort();
    let mut failures = Vec::new();
    for path in &files {
        let bytes = fs::read(path).unwrap();
        if let Some(why) = rewrite_mismatch(&bytes) {
            failures.push(format!("{}: rewrite: {why}", path.display()));
        }
        if let Some(why) = midi_mismatch(&bytes) {
            failures.push(format!("{}: SMF: {why}", path.display()));
        }
    }
    eprintln!(
        "{} pattern files under {}, {} failures",
        files.len(),
        dir.display(),
        failures.len()
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
