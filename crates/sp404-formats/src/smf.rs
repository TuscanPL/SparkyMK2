//! Pattern ↔ Standard MIDI File. Export follows the official app's rules
//! (`docs/re/04-patterns.md`, "Export as SMF"); import ([`to_pattern`]) is its inverse.

use std::collections::{HashMap, VecDeque};

use sp404_proto::PadIndex;

use crate::FormatError;
use crate::pattern::{DEFAULT_OFF_VELOCITY, Event, PPQ, Pattern};

/// Note offset by pad position: pad 13 (bottom-left) = 36, pad 1 = 48.
const PAD_NOTE: [u8; 16] = [12, 13, 14, 15, 8, 9, 10, 11, 4, 5, 6, 7, 0, 1, 2, 3];
const NOTE_BASE: u8 = 36;

/// Encode `pattern` as a format-0 SMF. `bank_tempo` is BPM × 100 of the pattern's bank.
pub fn from_pattern(pattern: &Pattern, bank_tempo: u16) -> Vec<u8> {
    // (tick, bytes); the stable sort below keeps insertion order within a tick.
    let mut events: Vec<(u32, Vec<u8>)> = Vec::new();
    let tempo = u32::try_from(60_000_000u64 * 100 / u64::from(bank_tempo.max(1)))
        .unwrap_or(u32::MAX)
        .min(0xFF_FFFF);
    events.push((0, meta(0x51, &tempo.to_be_bytes()[1..])));

    let beats = pattern.beats_per_bar();
    let time_signature = beats.map(|n| meta(0x58, &[n, 2, 1, 0x60]));
    let mut tick0_notes_done = false;

    for event in &pattern.events {
        if !tick0_notes_done && event.tick() > 0 {
            if let Some(ts) = &time_signature {
                events.push((0, ts.clone()));
            }
            tick0_notes_done = true;
        }
        match *event {
            Event::Note {
                tick,
                pad,
                pitch,
                velocity,
                off_velocity,
                length,
                ..
            } => {
                let channel = (pad.bank() as u8).min(15);
                let note = NOTE_BASE + PAD_NOTE[usize::from(pad.pad())];
                let off = tick + u32::from(length);
                let aftertouch = (pitch != 0).then(|| {
                    let v = (if pitch & 0x80 != 0 { 64 } else { 0 }) + (pitch & 0x7F);
                    vec![0xA0 | channel, note, v & 0x7F]
                });
                if let Some(at) = &aftertouch {
                    events.push((tick, at.clone()));
                }
                events.push((tick, vec![0x90 | channel, note, velocity.min(127)]));
                if let Some(at) = aftertouch {
                    events.push((off, at));
                }
                events.push((off, vec![0x80 | channel, note, off_velocity & 0x7F]));
            }
            Event::Control {
                tick,
                channel,
                controller,
                value,
                ..
            } => events.push((
                tick,
                vec![0xB0 | (channel & 0x0F), controller & 0x7F, value & 0x7F],
            )),
            Event::NoOp { .. } => {}
        }
    }
    if !tick0_notes_done {
        if let Some(ts) = &time_signature {
            events.push((0, ts.clone()));
        }
    }
    if let Some(ts) = time_signature {
        events.push((pattern.length, ts));
    }
    events.sort_by_key(|(tick, _)| *tick);
    let end = events.last().map_or(0, |(t, _)| *t).max(pattern.length);

    let mut track = Vec::new();
    let mut now = 0;
    // Running status, as the app's MIDI writer uses: a channel message repeating the
    // previous event's status byte omits it. Meta events break the run.
    let mut last_status = None;
    for (tick, bytes) in events {
        write_varlen(&mut track, tick - now);
        let status = bytes[0];
        if status < 0xF0 && last_status == Some(status) {
            track.extend_from_slice(&bytes[1..]);
        } else {
            track.extend_from_slice(&bytes);
        }
        last_status = Some(status);
        now = tick;
    }
    write_varlen(&mut track, end - now);
    track.extend_from_slice(&[0xFF, 0x2F, 0x00]);

    let mut out = Vec::with_capacity(22 + track.len());
    out.extend_from_slice(b"MThd");
    out.extend_from_slice(&6u32.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&PPQ.to_be_bytes());
    out.extend_from_slice(b"MTrk");
    out.extend_from_slice(&(track.len() as u32).to_be_bytes());
    out.extend_from_slice(&track);
    out
}

fn meta(kind: u8, data: &[u8]) -> Vec<u8> {
    let mut m = vec![0xFF, kind, data.len() as u8];
    m.extend_from_slice(data);
    m
}

fn write_varlen(out: &mut Vec<u8>, mut value: u32) {
    let mut buf = [0u8; 5];
    let mut i = buf.len() - 1;
    buf[i] = (value & 0x7F) as u8;
    value >>= 7;
    while value > 0 {
        i -= 1;
        buf[i] = 0x80 | (value & 0x7F) as u8;
        value >>= 7;
    }
    out.extend_from_slice(&buf[i..]);
}

/// Options for [`to_pattern`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImportOptions {
    /// Pattern length in bars. Default: enough whole bars to reach the file's end of
    /// track (or its last event, if later).
    pub bars: Option<u8>,
    /// Beats per bar (x/4). Default: the file's first time signature, else 4/4.
    pub beats_per_bar: Option<u8>,
    /// Import control changes as control records. Off by default: DAW exports carry
    /// setup controllers (volume, pan, reset) at tick 0, and no pattern recorded on the
    /// unit has a control record, so how the unit plays them back is unverified.
    pub controls: bool,
}

/// The result of [`to_pattern`], with what did not fit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MidiImport {
    pub pattern: Pattern,
    /// BPM × 100 from the file's first tempo event, 120 BPM (the SMF default) if it has
    /// none. A pattern file stores no tempo: it plays at its bank's tempo (global
    /// parameter `21 + bank`), so the caller sets that.
    pub bank_tempo: u16,
    /// Later tempo events that change the tempo. Positions stay in beats, so notes keep
    /// their place in the bar, but the pattern plays at one tempo.
    pub tempo_changes: usize,
    /// Notes on channels 11–16 or outside notes 36–51, which have no pad.
    pub unmapped_notes: usize,
    /// Notes dropped because they start at or after the pattern end.
    pub dropped_notes: usize,
    /// Notes whose gate was cut at the pattern end (or at the 65535-tick maximum).
    pub shortened_notes: usize,
}

enum Msg {
    On {
        key: (u8, u8),
        velocity: u8,
    },
    Off {
        key: (u8, u8),
        velocity: u8,
    },
    Aftertouch {
        key: (u8, u8),
        value: u8,
    },
    Control {
        channel: u8,
        controller: u8,
        value: u8,
    },
    Tempo(u32),
    TimeSignature(u8, u8),
    EndOfTrack,
}

/// Standard MIDI File → pattern, the inverse of [`from_pattern`]: bank A–J from MIDI
/// channels 1–10, pad from the note through the same pad-to-note table, and a pitched
/// note from a polyphonic aftertouch on its note-on tick.
///
/// Ticks are rescaled to 480 PPQ (rounded to the nearest tick) and the pattern gets
/// whole bars. A note-off closes the oldest open note on its key; notes still open at
/// the end are closed there.
pub fn to_pattern(smf: &[u8], options: ImportOptions) -> Result<MidiImport, FormatError> {
    let (division, events) = read_smf(smf)?;
    let division = u64::from(division);
    let quantise = |t: u64| (t * u64::from(PPQ) + division / 2) / division;

    let beats = match options.beats_per_bar {
        Some(b) => b,
        None => events
            .iter()
            .find_map(|(_, m)| match *m {
                Msg::TimeSignature(n, d) => Some(quarters_per_bar(n, d)),
                _ => None,
            })
            .unwrap_or(Some(4))
            .ok_or(FormatError::BadMidi(
                "time signature has no SP-404 equivalent (1/4 to 7/4)",
            ))?,
    };
    if !(1..=7).contains(&beats) {
        return Err(FormatError::BadMidi("beats per bar must be 1 to 7"));
    }

    let mut tempos = events.iter().filter_map(|(_, m)| match *m {
        Msg::Tempo(us) => Some(us),
        _ => None,
    });
    let first_tempo = tempos.next().unwrap_or(500_000).max(1);
    let mut tempo_changes = 0;
    let mut last = first_tempo;
    for us in tempos {
        tempo_changes += usize::from(us != last);
        last = us;
    }
    // Inverse of the export's truncate(60,000,000 / (tempo / 100)).
    let bank_tempo = ((6_000_000_000 + u64::from(first_tempo) / 2) / u64::from(first_tempo))
        .clamp(1, u64::from(u16::MAX)) as u16;

    struct Open {
        on: u64,
        velocity: u8,
        pitch: u8,
        seq: usize,
    }
    struct Closed {
        key: (u8, u8),
        open: Open,
        off: u64,
        off_velocity: u8,
    }
    let mut open: HashMap<(u8, u8), VecDeque<Open>> = HashMap::new();
    let mut aftertouch: HashMap<(u8, u8), (u64, u8)> = HashMap::new();
    let mut closed = Vec::new();
    let mut controls = Vec::new();
    let mut end = 0;
    for (seq, &(tick, ref msg)) in events.iter().enumerate() {
        end = end.max(tick);
        match *msg {
            Msg::On { key, velocity } => {
                let pitch = match aftertouch.remove(&key) {
                    Some((t, v)) if t == tick => pitch_byte(v),
                    _ => 0,
                };
                open.entry(key).or_default().push_back(Open {
                    on: tick,
                    velocity,
                    pitch,
                    seq,
                });
            }
            Msg::Off { key, velocity } => {
                // The export repeats the aftertouch before the note-off; it belongs to
                // this note, not to a note starting on the same tick.
                aftertouch.remove(&key);
                if let Some(o) = open.get_mut(&key).and_then(VecDeque::pop_front) {
                    closed.push(Closed {
                        key,
                        open: o,
                        off: tick,
                        off_velocity: velocity,
                    });
                }
            }
            Msg::Aftertouch { key, value } => {
                aftertouch.insert(key, (tick, value));
            }
            Msg::Control {
                channel,
                controller,
                value,
            } if options.controls => controls.push((tick, seq, channel, controller, value)),
            _ => {}
        }
    }
    for (key, queue) in open {
        closed.extend(queue.into_iter().map(|o| Closed {
            key,
            open: o,
            off: end,
            off_velocity: DEFAULT_OFF_VELOCITY,
        }));
    }

    let ticks_per_bar = u64::from(beats) * u64::from(PPQ);
    let bars = match options.bars {
        Some(b) => b,
        None => u8::try_from(quantise(end).div_ceil(ticks_per_bar).max(1))
            .map_err(|_| FormatError::BadMidi("longer than 255 bars"))?,
    };
    let mut pattern = Pattern::new(bars, beats)?;
    let length = u64::from(pattern.length);

    let (mut unmapped_notes, mut dropped_notes, mut shortened_notes) = (0, 0, 0);
    let mut items: Vec<(u64, usize, Event)> = Vec::with_capacity(closed.len() + controls.len());
    for note in closed {
        let (channel, key) = note.key;
        let Some(pad) = pad_for(channel, key) else {
            unmapped_notes += 1;
            continue;
        };
        let on = quantise(note.open.on);
        if on >= length {
            dropped_notes += 1;
            continue;
        }
        let gate = quantise(note.off).saturating_sub(on).max(1);
        let kept = gate.min(length - on).min(u64::from(u16::MAX));
        shortened_notes += usize::from(kept < gate);
        items.push((
            on,
            note.open.seq,
            Event::Note {
                tick: on as u32,
                pad,
                pitch: note.open.pitch,
                velocity: note.open.velocity,
                off_velocity: note.off_velocity,
                length: kept as u16,
                flags: 0,
            },
        ));
    }
    for (tick, seq, channel, controller, value) in controls {
        let tick = quantise(tick);
        if tick < length {
            items.push((
                tick,
                seq,
                Event::Control {
                    tick: tick as u32,
                    channel,
                    controller,
                    value,
                    // No control record has been seen in a real file; zero is a guess.
                    flags: 0,
                    unknown: [0; 3],
                },
            ));
        }
    }
    items.sort_by_key(|&(tick, seq, _)| (tick, seq));
    pattern.events = items.into_iter().map(|(_, _, e)| e).collect();
    Ok(MidiImport {
        pattern,
        bank_tempo,
        tempo_changes,
        unmapped_notes,
        dropped_notes,
        shortened_notes,
    })
}

/// Bar length in quarter notes of an `n`/2^`d` time signature, if whole.
fn quarters_per_bar(n: u8, d: u8) -> Option<u8> {
    let denominator = 1u32.checked_shl(u32::from(d))?;
    let quarters = u32::from(n) * 4;
    (quarters % denominator == 0)
        .then(|| u8::try_from(quarters / denominator).ok())
        .flatten()
        .filter(|b| (1..=7).contains(b))
}

/// Inverse of the export's aftertouch value: v = (64 if bit 7) + (byte 3 & 0x7F). Every
/// pitched note seen has either bit 7 set and a value below 64 (`0x82`–`0x99`), or bit 7
/// clear and a value below 64 (`0x02`–`0x0E`), so splitting at 64 recovers both.
fn pitch_byte(v: u8) -> u8 {
    if v >= 64 { 0x80 | (v - 64) } else { v }
}

/// Inverse of the export's channel and note mapping.
fn pad_for(channel: u8, note: u8) -> Option<PadIndex> {
    let offset = note.checked_sub(NOTE_BASE)?;
    let pad = PAD_NOTE.iter().position(|&n| n == offset)?;
    PadIndex::from_bank_pad(u16::from(channel), pad as u16)
}

/// The division and every event of every track, in time order (tracks in file order
/// within a tick).
fn read_smf(bytes: &[u8]) -> Result<(u16, Vec<(u64, Msg)>), FormatError> {
    let mut r = Reader { bytes, pos: 0 };
    if r.take(4)? != b"MThd" {
        return Err(FormatError::BadMagic);
    }
    let header_len = r.u32()? as usize;
    if header_len < 6 {
        return Err(FormatError::BadMidi("header too short"));
    }
    let header = r.take(header_len)?;
    let format = u16::from_be_bytes([header[0], header[1]]);
    let division = u16::from_be_bytes([header[4], header[5]]);
    if format > 1 {
        return Err(FormatError::BadMidi("format 2 files are not supported"));
    }
    if division & 0x8000 != 0 || division == 0 {
        return Err(FormatError::BadMidi("SMPTE time division is not supported"));
    }
    let mut events = Vec::new();
    while r.pos + 8 <= bytes.len() {
        let id = r.take(4)?;
        let len = r.u32()? as usize;
        let chunk = r.take(len)?;
        if id == b"MTrk" {
            read_track(chunk, &mut events)?;
        }
    }
    // Stable: same-tick events keep track and file order.
    events.sort_by_key(|&(tick, _)| tick);
    Ok((division, events))
}

fn read_track(track: &[u8], out: &mut Vec<(u64, Msg)>) -> Result<(), FormatError> {
    let mut r = Reader {
        bytes: track,
        pos: 0,
    };
    let mut tick = 0u64;
    let mut running = None;
    while r.pos < track.len() {
        tick += u64::from(r.varlen()?);
        let first = r.u8()?;
        let (status, data) = if first & 0x80 != 0 {
            (first, None)
        } else {
            let status = running.ok_or(FormatError::BadMidi("data byte without a status"))?;
            (status, Some(first))
        };
        match status {
            0x80..=0xEF => {
                running = Some(status);
                let a = match data {
                    Some(d) => d,
                    None => r.u8()?,
                } & 0x7F;
                let b = if matches!(status & 0xF0, 0xC0 | 0xD0) {
                    0
                } else {
                    r.u8()? & 0x7F
                };
                let channel = status & 0x0F;
                let key = (channel, a);
                let msg = match status & 0xF0 {
                    0x80 => Msg::Off { key, velocity: b },
                    // A note-on with velocity 0 is a note-off with velocity 64.
                    0x90 if b == 0 => Msg::Off {
                        key,
                        velocity: DEFAULT_OFF_VELOCITY,
                    },
                    0x90 => Msg::On { key, velocity: b },
                    0xA0 => Msg::Aftertouch { key, value: b },
                    0xB0 => Msg::Control {
                        channel,
                        controller: a,
                        value: b,
                    },
                    _ => continue,
                };
                out.push((tick, msg));
            }
            0xF0 | 0xF7 => {
                running = None;
                let len = r.varlen()? as usize;
                r.take(len)?;
            }
            0xFF => {
                running = None;
                let kind = r.u8()?;
                let len = r.varlen()? as usize;
                let d = r.take(len)?;
                match (kind, d.len()) {
                    (0x2F, _) => {
                        out.push((tick, Msg::EndOfTrack));
                        break;
                    }
                    (0x51, 3) => {
                        out.push((tick, Msg::Tempo(u32::from_be_bytes([0, d[0], d[1], d[2]]))))
                    }
                    (0x58, 2..) => out.push((tick, Msg::TimeSignature(d[0], d[1]))),
                    _ => {}
                }
            }
            _ => return Err(FormatError::BadMidi("unknown status byte")),
        }
    }
    Ok(())
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], FormatError> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&e| e <= self.bytes.len())
            .ok_or(FormatError::BadMidi("truncated"))?;
        let s = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    fn u8(&mut self) -> Result<u8, FormatError> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, FormatError> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))
    }

    fn varlen(&mut self) -> Result<u32, FormatError> {
        let mut value = 0u32;
        for _ in 0..4 {
            let b = self.u8()?;
            value = (value << 7) | u32::from(b & 0x7F);
            if b & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(FormatError::BadMidi("variable-length number over 4 bytes"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pattern::NewNote;

    fn pattern(records: &[[u8; 8]]) -> Pattern {
        Pattern::parse(&records.concat()).unwrap()
    }

    #[test]
    fn varlen() {
        let mut v = Vec::new();
        for n in [0, 0x7F, 0x80, 7680, 0x0FFF_FFFF] {
            write_varlen(&mut v, n);
        }
        assert_eq!(
            v,
            [0x00, 0x7F, 0x81, 0x00, 0xBC, 0x00, 0xFF, 0xFF, 0xFF, 0x7F]
        );
    }

    #[test]
    fn running_status_within_a_channel() {
        // D13 and D14 together at tick 0, gate 5, pattern length 10.
        let p = pattern(&[
            [0x00, 0x6B, 0, 0, 0x7F, 0x40, 0x05, 0],
            [0x0A, 0x6C, 0, 0, 0x7F, 0x40, 0x05, 0],
            [0, 0x8C, 0, 0, 0, 0, 0, 0],
            [0xFF, 0, 0, 0, 0x07, 0, 0, 1],
        ]);
        let smf = from_pattern(&p, 12000);
        let expected: Vec<u8> = [
            &[0x00, 0xFF, 0x51, 0x03, 0x07, 0xA1, 0x20][..], // 500000 µs = 120 BPM
            &[0x00, 0x93, 36, 0x7F],                         // D13 on
            &[0x00, 37, 0x7F],                               // D14 on, running status
            &[0x00, 0xFF, 0x58, 0x04, 4, 2, 1, 0x60],        // code 7 falls back to 4/4
            &[0x05, 0x83, 36, 0x40],
            &[0x00, 37, 0x40], // running status again
            &[0x05, 0xFF, 0x58, 0x04, 4, 2, 1, 0x60],
            &[0x00, 0xFF, 0x2F, 0x00],
        ]
        .concat();
        assert_eq!(&smf[22..], &expected[..]);
    }

    #[test]
    fn follows_app_export_rules() {
        // D13 kick at 0 (plain), C8 pitched at 480, end at 960, 4/4.
        let p = pattern(&[
            [0xFF, 0x6B, 0, 0, 0x7F, 0x40, 0x23, 0],
            [0xE1, 0x80, 0, 0, 0, 0, 0, 0],
            [0xFF, 0x56, 0, 0x8D, 0x7F, 0x40, 0x10, 0],
            [0xE1, 0x80, 0, 0, 0, 0, 0, 0],
            [0, 0x8C, 0, 0, 0, 0, 0, 0],
            [4, 0, 0, 0, 0, 0x80, 4, 1],
        ]);
        assert_eq!(p.length, 960);
        let smf = from_pattern(&p, 9000);
        assert_eq!(&smf[..14], b"MThd\0\0\0\x06\0\0\0\x01\x01\xE0");
        let track = &smf[22..];
        let expected: Vec<u8> = [
            &[0x00, 0xFF, 0x51, 0x03, 0x0A, 0x2C, 0x2A][..], // 666666 µs = 90 BPM
            &[0x00, 0x93, 36, 0x7F],                         // D13 → channel 4, note 36
            &[0x00, 0xFF, 0x58, 0x04, 4, 2, 1, 0x60],        // time signature after tick-0 notes
            &[0x23, 0x83, 36, 0x40],                         // note off at 35
            &[0x83, 0x3D, 0xA2, 47, 77],                     // tick 480: C8 aftertouch, v = 64 + 13
            &[0x00, 0x92, 47, 0x7F],                         // C8 = channel 3, pad 8 → note 36 + 11
            &[0x10, 0xA2, 47, 77],
            &[0x00, 0x82, 47, 0x40],
            &[0x83, 0x50, 0xFF, 0x58, 0x04, 4, 2, 1, 0x60], // at 960
            &[0x00, 0xFF, 0x2F, 0x00],
        ]
        .concat();
        assert_eq!(track, &expected[..]);
        assert_eq!(
            u32::from_be_bytes(smf[18..22].try_into().unwrap()) as usize,
            expected.len()
        );
    }

    fn chunk(id: &[u8], body: &[u8]) -> Vec<u8> {
        [id, &(body.len() as u32).to_be_bytes(), body].concat()
    }

    /// Format 1, 96 PPQ, 6/8: a conductor track with a tempo change and a note track
    /// using running status, note-on velocity 0, an aftertouch-pitched note and notes
    /// without a pad.
    fn daw_file() -> Vec<u8> {
        let conductor: Vec<u8> = [
            &[0x00, 0xFF, 0x58, 0x04, 6, 3, 0x18, 0x08][..],
            &[0x00, 0xFF, 0x51, 0x03, 0x0A, 0x2C, 0x2A], // 90 BPM
            &[0x83, 0x00, 0xFF, 0x51, 0x03, 0x07, 0xA1, 0x20], // 120 BPM at beat 4
            &[0x00, 0xFF, 0x2F, 0x00],
        ]
        .concat();
        let notes: Vec<u8> = [
            &[0x00, 0x90, 48, 100][..],  // A1 on
            &[0x00, 60, 80],             // running status; note 60 has no pad
            &[0x30, 48, 0],              // A1 off at 48 (velocity 0)
            &[0x00, 0x9A, 36, 127],      // channel 11 has no bank
            &[0x00, 0xA3, 47, 77],       // aftertouch 77 → pitch 0x8D
            &[0x00, 0x93, 47, 127],      // D8 on at 48
            &[0x81, 0x40, 0x91, 48, 80], // B1 on at 240
            &[0x00, 0x83, 47, 32],       // D8 off
            &[0x00, 0x80, 60, 64],
            &[0x00, 0x8A, 36, 64],
            &[0x50, 0x92, 48, 127],          // C1 on at 320
            &[0x28, 0x82, 48, 64],           // C1 off at 360
            &[0x28, 0x81, 48, 64],           // B1 off at 400
            &[0x81, 0x48, 0xFF, 0x2F, 0x00], // end at 600
        ]
        .concat();
        [
            chunk(b"MThd", &[0, 1, 0, 2, 0, 96]),
            chunk(b"MTrk", &conductor),
            chunk(b"MTrk", &notes),
        ]
        .concat()
    }

    fn note(pad: &str, tick: u32, length: u16, velocity: u8, off: u8, pitch: u8) -> Event {
        Event::Note {
            tick,
            pad: pad.parse().unwrap(),
            pitch,
            velocity,
            off_velocity: off,
            length,
            flags: 0,
        }
    }

    #[test]
    fn imports_a_daw_file() {
        let import = to_pattern(&daw_file(), ImportOptions::default()).unwrap();
        assert_eq!(import.bank_tempo, 9000);
        assert_eq!(import.tempo_changes, 1);
        assert_eq!(import.unmapped_notes, 2);
        assert_eq!((import.dropped_notes, import.shortened_notes), (0, 0));
        let p = &import.pattern;
        // Ends at 3000 ticks; 6/8 is three quarters a bar, so three bars.
        assert_eq!(
            (p.trailer.unwrap().bars, p.beats_per_bar(), p.length),
            (3, Some(3), 4320)
        );
        assert_eq!(
            p.events,
            [
                note("A1", 0, 240, 100, 64, 0),
                note("D8", 240, 960, 127, 32, 0x8D),
                note("B1", 1200, 800, 80, 64, 0),
                note("C1", 1600, 200, 127, 64, 0),
            ]
        );
    }

    #[test]
    fn clips_to_the_pattern_length() {
        let options = ImportOptions {
            bars: Some(1),
            ..ImportOptions::default()
        };
        let import = to_pattern(&daw_file(), options).unwrap();
        assert_eq!(import.pattern.length, 1440);
        assert_eq!((import.dropped_notes, import.shortened_notes), (1, 1));
        assert_eq!(
            import.pattern.events[2..],
            [note("B1", 1200, 240, 80, 64, 0)]
        );
        assert!(import.pattern.to_bytes().is_ok());
    }

    #[test]
    fn rejects_what_has_no_pattern_equivalent() {
        let mut file = daw_file();
        file[12] = 0xE7; // SMPTE division
        assert!(to_pattern(&file, ImportOptions::default()).is_err());
        let mut file = daw_file();
        file[26] = 7; // 7/8 is not a whole number of quarters
        assert!(to_pattern(&file, ImportOptions::default()).is_err());
        let options = ImportOptions {
            beats_per_bar: Some(4),
            ..ImportOptions::default()
        };
        assert!(to_pattern(&file, options).is_ok());
        assert!(to_pattern(b"RIFF", ImportOptions::default()).is_err());
    }

    #[test]
    fn pattern_survives_a_midi_round_trip() {
        let mut p = Pattern::new(2, 3).unwrap();
        for (pad, tick, length, velocity, pitch) in [
            ("A13", 0, 120, 127, 0),
            ("J16", 0, 2880, 64, 0x8D),
            ("A13", 120, 1, 1, 0x02),
            ("E5", 1439, 30, 100, 0x99),
            ("E5", 1469, 10, 100, 0),
        ] {
            p.add_note(NewNote {
                pitch,
                ..NewNote::new(pad.parse().unwrap(), tick, length, velocity)
            })
            .unwrap();
        }
        p.events.insert(
            1,
            Event::Control {
                tick: 0,
                channel: 15,
                controller: 7,
                value: 100,
                flags: 0,
                unknown: [0; 3],
            },
        );
        let smf = from_pattern(&p, 13350);
        let options = ImportOptions {
            controls: true,
            ..ImportOptions::default()
        };
        let back = to_pattern(&smf, options).unwrap();
        assert_eq!(back.bank_tempo, 13350);
        assert_eq!(back.pattern, p);
        assert_eq!(back.pattern.to_bytes().unwrap(), p.to_bytes().unwrap());
    }
}
