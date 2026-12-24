//! `PTN/PTNnnnnn.BIN` pattern files. Layout: `docs/re/04-patterns.md`.
//!
//! [`Pattern::parse`] keeps every byte of the file, including the ones whose meaning is
//! not known, so that [`Pattern::to_bytes`] writes a parsed file back unchanged. That
//! matters because the unit edits patterns in place (erased notes stay behind as no-op
//! records, time fillers keep the layout of earlier takes), and a writer that only knew
//! the notes would silently rewrite all of that history.
//!
//! [`Pattern::new`] and [`Pattern::add_note`] build a pattern from scratch the way the
//! unit lays out a fresh recording; the defaults they pick are listed on each.

use sp404_proto::PadIndex;

use crate::FormatError;

/// Ticks per quarter note.
pub const PPQ: u16 = 480;

const RECORD: usize = 8;
const NOTE_FIRST: u8 = 0x2F;
/// E16 (group 0) or J16 (group 1). The app also reads `0x7F` as a note, but that would
/// be pad 81 of the group, i.e. the first pad of the next group, which a writer encodes
/// as `0x2F` + group 1. No file uses it, so it stays a [`Event::NoOp`] and round-trips.
const NOTE_LAST: u8 = 0x7E;
const END: u8 = 0x8C;
const CONTROL: u8 = 0x8E;
/// Bytes 1–7 of a time-filler record: no event, only byte 0 (the delta) matters.
const FILLER: [u8; 7] = [0x80, 0, 0, 0, 0, 0, 0];
const END_RECORD: [u8; RECORD] = [0, END, 0, 0, 0, 0, 0, 0];
const MAX_DELTA: u32 = 0xFF;
/// Pads per byte-2 group: banks A–E or F–J.
const GROUP_PADS: u16 = 5 * 16;

/// Off velocity the unit writes for a recorded note: 64 on all 1982 notes recorded on
/// the unit in the 2026-09 backup.
pub const DEFAULT_OFF_VELOCITY: u8 = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Note {
        tick: u32,
        pad: PadIndex,
        /// Byte 3: 0 for a plain note, otherwise the chromatic pitch value.
        pitch: u8,
        /// Byte 4, as stored (the app masks it to 7 bits for MIDI).
        velocity: u8,
        off_velocity: u8,
        /// Gate length in ticks.
        length: u16,
        /// Byte 2 bits other than the pad group (meaning unknown; `0x40` seen).
        flags: u8,
    },
    Control {
        tick: u32,
        channel: u8,
        controller: u8,
        value: u8,
        /// Byte 2 bits other than the channel.
        flags: u8,
        /// Bytes 3, 4 and 7, which the app does not read. No file seen has a control
        /// record, so their usual values are not known.
        unknown: [u8; 3],
    },
    /// A record that is neither a note, a control change nor a plain time filler: the
    /// unit and the app skip it, but it is kept for the round trip. Seen: erased notes
    /// (type `0x80` with the note's bytes 3–7 still in place) and `80 00 00 00 00 00 FF`.
    NoOp {
        tick: u32,
        /// Bytes 1–7 (byte 1 is the record type).
        bytes: [u8; 7],
    },
}

impl Event {
    pub fn tick(&self) -> u32 {
        match *self {
            Event::Note { tick, .. } | Event::Control { tick, .. } | Event::NoOp { tick, .. } => {
                tick
            }
        }
    }

    /// Bytes 1–7 of this event's record.
    fn record(&self) -> [u8; 7] {
        match *self {
            Event::Note {
                pad,
                pitch,
                velocity,
                off_velocity,
                length,
                flags,
                ..
            } => {
                let group = pad.index() / GROUP_PADS;
                let [lo, hi] = length.to_le_bytes();
                [
                    NOTE_FIRST + (pad.index() % GROUP_PADS) as u8,
                    (flags & 0xF0) | group as u8,
                    pitch,
                    velocity,
                    off_velocity,
                    lo,
                    hi,
                ]
            }
            Event::Control {
                channel,
                controller,
                value,
                flags,
                unknown,
                ..
            } => [
                CONTROL,
                (flags & 0xF0) | (channel & 0x0F),
                unknown[0],
                unknown[1],
                controller,
                value,
                unknown[2],
            ],
            Event::NoOp { bytes, .. } => bytes,
        }
    }
}

/// The 8 bytes after the end record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Trailer {
    /// Byte 0: pattern length in bars. Agrees with the end tick on 191 of 194 files; the
    /// other three end a little later (e.g. 4 bars, end at tick 7909).
    pub bars: u8,
    /// Bytes 1–3: zero in every file seen.
    pub bytes_1_3: [u8; 3],
    /// Byte 4: time signature code, see [`Trailer::beats_per_bar`].
    pub time_signature: u8,
    /// Bytes 5–6, unused by the app. `80 <bars>` on every pattern recorded on the unit,
    /// `00 01` on every pattern of one project that looks imported (see 04-patterns.md).
    pub bytes_5_6: [u8; 2],
    /// Byte 7: the app refuses the file when it is 0; 1 in every file seen.
    pub byte_7: u8,
}

impl Trailer {
    /// The trailer the unit writes for a pattern it recorded: `bars 00 00 00 ts 80 bars 01`.
    pub fn new(bars: u8, beats_per_bar: u8) -> Result<Self, FormatError> {
        let time_signature = time_signature_code(beats_per_bar)
            .ok_or(FormatError::BadPattern("time signature must be 1/4 to 7/4"))?;
        if bars == 0 {
            return Err(FormatError::BadPattern("a pattern needs at least one bar"));
        }
        Ok(Trailer {
            bars,
            bytes_1_3: [0; 3],
            time_signature,
            bytes_5_6: [0x80, bars],
            byte_7: 1,
        })
    }

    fn from_bytes(b: [u8; RECORD]) -> Self {
        Trailer {
            bars: b[0],
            bytes_1_3: [b[1], b[2], b[3]],
            time_signature: b[4],
            bytes_5_6: [b[5], b[6]],
            byte_7: b[7],
        }
    }

    fn to_bytes(self) -> [u8; RECORD] {
        let [b1, b2, b3] = self.bytes_1_3;
        let [b5, b6] = self.bytes_5_6;
        [
            self.bars,
            b1,
            b2,
            b3,
            self.time_signature,
            b5,
            b6,
            self.byte_7,
        ]
    }

    /// Beats per bar (the denominator is always 4). Codes 7 and up read as 4/4, as in
    /// the app.
    pub fn beats_per_bar(&self) -> u8 {
        match self.time_signature {
            code @ 1..=3 => code,
            code @ 4..=6 => code + 1,
            _ => 4,
        }
    }
}

/// Inverse of [`Trailer::beats_per_bar`].
fn time_signature_code(beats_per_bar: u8) -> Option<u8> {
    match beats_per_bar {
        4 => Some(0),
        1..=3 => Some(beats_per_bar),
        5..=7 => Some(beats_per_bar - 1),
        _ => None,
    }
}

/// What follows the events, kept as found so that odd files round-trip. Every file seen
/// has the default: a zero end record and nothing after the trailer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tail {
    /// The `0x8C` end record, or `None` if the file stops without one.
    pub end_record: Option<[u8; RECORD]>,
    /// Bytes after the trailer.
    pub after_trailer: Vec<u8>,
}

impl Default for Tail {
    fn default() -> Self {
        Tail {
            end_record: Some(END_RECORD),
            after_trailer: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    /// In file order, which is tick order. Events on the same tick keep their order.
    pub events: Vec<Event>,
    /// Tick of the end record: the pattern length.
    pub length: u32,
    /// Ticks of the time-filler records (`xx 80 00 00 00 00 00 00`) as the file has them.
    /// The unit leaves fillers from earlier takes in place, so their positions are not
    /// derivable from the events and must be kept for a byte-exact rewrite. A filler on
    /// the same tick as an event comes after it, as in every file seen. `to_bytes` adds
    /// whatever fillers are still needed, so this can be left empty.
    pub fillers: Vec<u32>,
    /// The 8 bytes after the end record, if present.
    pub trailer: Option<Trailer>,
    pub tail: Tail,
}

/// A note for [`Pattern::add_note`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NewNote {
    pub pad: PadIndex,
    pub tick: u32,
    /// Gate length in ticks, at least 1.
    pub length: u16,
    /// 1..=127.
    pub velocity: u8,
    pub off_velocity: u8,
    /// Byte 3: 0 for a plain note (see [`Event::Note`]).
    pub pitch: u8,
}

impl NewNote {
    /// A plain note with the off velocity the unit records ([`DEFAULT_OFF_VELOCITY`]).
    pub fn new(pad: PadIndex, tick: u32, length: u16, velocity: u8) -> Self {
        NewNote {
            pad,
            tick,
            length,
            velocity,
            off_velocity: DEFAULT_OFF_VELOCITY,
            pitch: 0,
        }
    }
}

/// A note as an editor sees it, for [`Pattern::with_notes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoteEdit {
    /// Which note of the original this is: an index into [`Pattern::notes`]. With
    /// `None`, the first not yet claimed original note with the same four fields is used,
    /// so an editor that keeps no ids still preserves the notes it did not touch.
    pub source: Option<usize>,
    pub tick: u32,
    pub pad: PadIndex,
    pub velocity: u8,
    pub length: u16,
    /// What the note carries besides. `None` takes it from the source note, or the
    /// defaults of a plain note when there is none.
    pub extra: Option<NoteExtra>,
}

/// The fields of a note an editor passes along without showing them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoteExtra {
    /// Byte 3: 0 for a plain note, otherwise the chromatic pitch value.
    pub pitch: u8,
    pub off_velocity: u8,
    /// The high bits of byte 2.
    pub flags: u8,
}

impl Pattern {
    /// The note events, in order. Their positions in this list are what
    /// [`NoteEdit::source`] refers to.
    pub fn notes(&self) -> impl Iterator<Item = &Event> {
        self.events
            .iter()
            .filter(|e| matches!(e, Event::Note { .. }))
    }

    /// This pattern with its notes replaced by `notes`, keeping everything an editor does
    /// not show.
    ///
    /// A note traced back to an original note (see [`NoteEdit::source`]) keeps that note's
    /// pitch, off velocity and byte-2 flags; any other note is new and gets the defaults
    /// of [`Pattern::add_note`]. [`NoteEdit::extra`] overrides both. Controls, no-op records, fillers and the trailer stay as
    /// they are, and notes left on their original tick keep their place among the events
    /// on it, so passing the notes back unchanged writes the same file.
    ///
    /// New or changed notes are checked as in `add_note` and their gates cut at the
    /// pattern end; untouched notes are kept exactly as read.
    pub fn with_notes(&self, notes: &[NoteEdit]) -> Result<Pattern, FormatError> {
        // (original event index, event) for every note of the original.
        let originals: Vec<(usize, Event)> = self
            .events
            .iter()
            .enumerate()
            .filter(|(_, e)| matches!(e, Event::Note { .. }))
            .map(|(i, e)| (i, *e))
            .collect();
        let fields = |e: &Event| match *e {
            Event::Note {
                tick,
                pad,
                velocity,
                length,
                ..
            } => (tick, pad, velocity, length),
            _ => unreachable!(),
        };
        let extra = |e: &Event| match *e {
            Event::Note {
                pitch,
                off_velocity,
                flags,
                ..
            } => NoteExtra {
                pitch,
                off_velocity,
                flags,
            },
            _ => unreachable!(),
        };
        let mut claimed = vec![false; originals.len()];
        for edit in notes {
            if let Some(i) = edit.source {
                if i >= originals.len() {
                    return Err(FormatError::BadPattern(
                        "edited note has no such source note",
                    ));
                }
                if std::mem::replace(&mut claimed[i], true) {
                    return Err(FormatError::BadPattern(
                        "two edited notes share a source note",
                    ));
                }
            }
        }

        // (tick, rank, input order, event): rank keeps an original event's place on its
        // tick; new and moved notes go after everything already there.
        let mut items: Vec<(u32, usize, usize, Event)> = self
            .events
            .iter()
            .enumerate()
            .filter(|(_, e)| !matches!(e, Event::Note { .. }))
            .map(|(i, e)| (e.tick(), i, 0, *e))
            .collect();
        for (order, edit) in notes.iter().enumerate() {
            let key = (edit.tick, edit.pad, edit.velocity, edit.length);
            let same = |e: &Event| fields(e) == key && edit.extra.is_none_or(|x| x == extra(e));
            let source = edit.source.or_else(|| {
                let i = (0..originals.len())
                    .find(|&i| !claimed[i] && same(&originals[i].1))?;
                claimed[i] = true;
                Some(i)
            });
            let (rank, base) = match source.map(|i| originals[i]) {
                Some((index, original)) if same(&original) => {
                    items.push((edit.tick, index, order, original));
                    continue;
                }
                Some((index, original)) => {
                    let rank = if original.tick() == edit.tick {
                        index
                    } else {
                        usize::MAX
                    };
                    (rank, original)
                }
                None => (
                    usize::MAX,
                    Event::Note {
                        tick: 0,
                        pad: edit.pad,
                        pitch: 0,
                        velocity: 0,
                        off_velocity: DEFAULT_OFF_VELOCITY,
                        length: 0,
                        flags: 0,
                    },
                ),
            };
            let NoteExtra {
                pitch,
                off_velocity,
                flags,
            } = edit.extra.unwrap_or_else(|| extra(&base));
            let length = self.checked_gate(edit.tick, edit.length, edit.velocity)?;
            items.push((
                edit.tick,
                rank,
                order,
                Event::Note {
                    tick: edit.tick,
                    pad: edit.pad,
                    pitch,
                    velocity: edit.velocity,
                    off_velocity,
                    length,
                    flags,
                },
            ));
        }
        items.sort_by_key(|&(tick, rank, order, _)| (tick, rank, order));
        Ok(Pattern {
            events: items.into_iter().map(|(_, _, _, e)| e).collect(),
            ..self.clone()
        })
    }

    /// This pattern resized to `bars` bars of `beats_per_bar`/4.
    ///
    /// When the shape is already that, the pattern comes back unchanged, so an odd file
    /// whose end tick is not a whole number of bars is still rewritten byte for byte.
    /// Otherwise the end moves to the new length, events from there on are dropped,
    /// gates are cut at the new end, and the trailer gets the new bars and time signature
    /// (bytes 5–6 too, when they hold the unit's `80 <bars>`). A file without a trailer
    /// can change its length but not its time signature.
    pub fn with_shape(&self, bars: u8, beats_per_bar: u8) -> Result<Pattern, FormatError> {
        let code = time_signature_code(beats_per_bar)
            .ok_or(FormatError::BadPattern("time signature must be 1/4 to 7/4"))?;
        if bars == 0 {
            return Err(FormatError::BadPattern("a pattern needs at least one bar"));
        }
        let length = u32::from(bars) * u32::from(beats_per_bar) * u32::from(PPQ);
        let same_signature = self.beats_per_bar().unwrap_or(4) == beats_per_bar;
        if length == self.length && same_signature {
            return Ok(self.clone());
        }
        let trailer = match self.trailer {
            Some(mut t) => {
                t.bars = bars;
                t.time_signature = code;
                if t.bytes_5_6[0] == 0x80 {
                    t.bytes_5_6[1] = bars;
                }
                Some(t)
            }
            None if same_signature => None,
            None => {
                return Err(FormatError::BadPattern(
                    "this file has no trailer to hold a time signature",
                ));
            }
        };
        let events = self
            .events
            .iter()
            .filter(|e| e.tick() < length)
            .map(|&e| match e {
                Event::Note {
                    tick,
                    length: gate,
                    pad,
                    pitch,
                    velocity,
                    off_velocity,
                    flags,
                } => Event::Note {
                    tick,
                    pad,
                    pitch,
                    velocity,
                    off_velocity,
                    length: gate.min(u16::try_from(length - tick).unwrap_or(u16::MAX)),
                    flags,
                },
                other => other,
            })
            .collect();
        Ok(Pattern {
            events,
            length,
            trailer,
            ..self.clone()
        })
    }

    /// The checks [`Pattern::add_note`] makes; returns the gate cut at the pattern end.
    fn checked_gate(&self, tick: u32, length: u16, velocity: u8) -> Result<u16, FormatError> {
        if tick >= self.length {
            return Err(FormatError::BadPattern(
                "note starts at or after the pattern end",
            ));
        }
        if length == 0 {
            return Err(FormatError::BadPattern(
                "note length must be at least 1 tick",
            ));
        }
        if !(1..=127).contains(&velocity) {
            return Err(FormatError::BadPattern("velocity must be 1 to 127"));
        }
        let room = u16::try_from(self.length - tick).unwrap_or(u16::MAX);
        Ok(length.min(room))
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, FormatError> {
        if bytes.len() % RECORD != 0 || bytes.is_empty() {
            return Err(FormatError::BadPattern("length is not a multiple of 8"));
        }
        let mut events = Vec::new();
        let mut fillers = Vec::new();
        let mut tick = 0u32;
        let mut records = bytes.chunks_exact(RECORD);
        let mut end_record = None;
        for r in records.by_ref() {
            let body: [u8; 7] = r[1..].try_into().unwrap();
            match r[1] {
                NOTE_FIRST..=NOTE_LAST => {
                    let group = u16::from(r[2] & 0x0F);
                    let index = group * GROUP_PADS + u16::from(r[1] - NOTE_FIRST);
                    let pad = PadIndex::new(index)
                        .ok_or(FormatError::BadPattern("note on a pad beyond J16"))?;
                    events.push(Event::Note {
                        tick,
                        pad,
                        pitch: r[3],
                        velocity: r[4],
                        off_velocity: r[5],
                        length: u16::from_le_bytes([r[6], r[7]]),
                        flags: r[2] & 0xF0,
                    });
                }
                CONTROL => events.push(Event::Control {
                    tick,
                    channel: r[2] & 0x0F,
                    controller: r[5],
                    value: r[6],
                    flags: r[2] & 0xF0,
                    unknown: [r[3], r[4], r[7]],
                }),
                END => {
                    end_record = Some(r.try_into().unwrap());
                    break;
                }
                _ if body == FILLER => fillers.push(tick),
                _ => events.push(Event::NoOp { tick, bytes: body }),
            }
            tick += u32::from(r[0]);
        }
        let trailer = if end_record.is_some() {
            records
                .next()
                .map(|t| Trailer::from_bytes(t.try_into().unwrap()))
        } else {
            None
        };
        Ok(Pattern {
            events,
            length: tick,
            fillers,
            trailer,
            tail: Tail {
                end_record,
                after_trailer: records.flatten().copied().collect(),
            },
        })
    }

    /// An empty pattern of `bars` bars of `beats_per_bar`/4, with the trailer the unit
    /// writes for its own recordings ([`Trailer::new`]).
    pub fn new(bars: u8, beats_per_bar: u8) -> Result<Self, FormatError> {
        let trailer = Trailer::new(bars, beats_per_bar)?;
        Ok(Pattern {
            events: Vec::new(),
            length: u32::from(bars) * u32::from(beats_per_bar) * u32::from(PPQ),
            fillers: Vec::new(),
            trailer: Some(trailer),
            tail: Tail::default(),
        })
    }

    /// Add a note after any events already on its tick.
    ///
    /// The gate is shortened to end at the pattern end: no note in any file seen runs
    /// past it. Byte 2's unknown `0x40` flag is left clear, as on 97 % of recorded notes.
    pub fn add_note(&mut self, note: NewNote) -> Result<(), FormatError> {
        let length = self.checked_gate(note.tick, note.length, note.velocity)?;
        let at = self.events.partition_point(|e| e.tick() <= note.tick);
        self.events.insert(
            at,
            Event::Note {
                tick: note.tick,
                pad: note.pad,
                pitch: note.pitch,
                velocity: note.velocity,
                off_velocity: note.off_velocity,
                length,
                flags: 0,
            },
        );
        Ok(())
    }

    /// Encode as a `PTNnnnnn.BIN` file. A parsed file comes back byte for byte.
    ///
    /// Events are written in tick order (stable, so same-tick order is kept), with the
    /// stored [`fillers`](Self::fillers) between them. Where a gap is still longer than a
    /// record's 255-tick delta, fillers are added greedily: 255 ticks each and the
    /// remainder last, which is how every unedited file seen is laid out. A pattern that
    /// does not start with an event on tick 0 starts with a filler, as the unit does.
    pub fn to_bytes(&self) -> Result<Vec<u8>, FormatError> {
        let mut events: Vec<&Event> = self.events.iter().collect();
        events.sort_by_key(|e| e.tick());
        if events.last().is_some_and(|e| e.tick() > self.length) {
            return Err(FormatError::BadPattern("event after the pattern end"));
        }
        let mut fillers: Vec<u32> = self
            .fillers
            .iter()
            .copied()
            .filter(|&t| t < self.length)
            .collect();
        fillers.sort_unstable();
        fillers.dedup();

        let mut records: Vec<(u32, [u8; 7])> = Vec::with_capacity(events.len() + fillers.len());
        let mut fillers = fillers.into_iter().peekable();
        for event in events {
            while let Some(f) = fillers.next_if(|&f| f < event.tick()) {
                records.push((f, FILLER));
            }
            records.push((event.tick(), event.record()));
        }
        records.extend(fillers.map(|f| (f, FILLER)));
        if records.first().map_or(self.length > 0, |&(t, _)| t > 0) {
            records.insert(0, (0, FILLER));
        }

        let mut out = Vec::with_capacity((records.len() + 2) * RECORD);
        for (i, &(tick, body)) in records.iter().enumerate() {
            let next = records.get(i + 1).map_or(self.length, |&(t, _)| t);
            let mut gap = next - tick;
            let mut body = body;
            loop {
                let delta = gap.min(MAX_DELTA);
                out.push(delta as u8);
                out.extend_from_slice(&body);
                gap -= delta;
                if gap == 0 {
                    break;
                }
                body = FILLER;
            }
        }
        if let Some(end) = self.tail.end_record {
            out.extend_from_slice(&end);
            if let Some(trailer) = self.trailer {
                out.extend_from_slice(&trailer.to_bytes());
            }
            out.extend_from_slice(&self.tail.after_trailer);
        }
        Ok(out)
    }

    /// Beats per bar from the trailer (the denominator is always 4).
    pub fn beats_per_bar(&self) -> Option<u8> {
        self.trailer.map(|t| t.beats_per_bar())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(b: [u8; 8]) -> Vec<u8> {
        b.to_vec()
    }

    fn pad(name: &str) -> PadIndex {
        name.parse().unwrap()
    }

    #[test]
    fn delta_applies_after_each_record() {
        let bytes = [
            rec([0x10, 0x56, 0x00, 0x8D, 0x7F, 0x40, 0x77, 0x00]), // C8 at 0, then +16
            rec([0xFF, 0x80, 0, 0, 0, 0, 0, 0]),                   // filler +255
            rec([0x05, 0x6C, 0x40, 0x00, 0x7F, 0x40, 0x23, 0x00]), // D14 at 271 with flag
            rec([0x00, 0x2F, 0x01, 0x00, 0x64, 0x40, 0x10, 0x01]), // F1 at 276, length 272
            rec([0x00, END, 0, 0, 0, 0, 0, 0]),
            rec([0x04, 0, 0, 0, 0x03, 0x80, 0x04, 0x01]),
        ]
        .concat();
        let p = Pattern::parse(&bytes).unwrap();
        assert_eq!(p.length, 276);
        assert_eq!(p.beats_per_bar(), Some(3));
        assert_eq!(p.fillers, vec![16]);
        let ticks: Vec<u32> = p.events.iter().map(Event::tick).collect();
        assert_eq!(ticks, vec![0, 271, 276]);
        match p.events[0] {
            Event::Note {
                pad, pitch, length, ..
            } => {
                assert_eq!((pad.to_string(), pitch, length), ("C8".into(), 0x8D, 0x77));
            }
            _ => panic!(),
        }
        match p.events[1] {
            Event::Note { pad, flags, .. } => {
                assert_eq!((pad.to_string(), flags), ("D14".into(), 0x40))
            }
            _ => panic!(),
        }
        match p.events[2] {
            Event::Note {
                pad,
                velocity,
                length,
                ..
            } => {
                assert_eq!((pad.to_string(), velocity, length), ("F1".into(), 100, 272));
            }
            _ => panic!(),
        }
        assert_eq!(p.to_bytes().unwrap(), bytes);
    }

    #[test]
    fn rejects_ragged_files() {
        assert!(Pattern::parse(&[0; 7]).is_err());
    }

    #[test]
    fn keeps_what_it_does_not_understand() {
        let bytes = [
            rec([0x00, 0x2F, 0x00, 0x8D, 0x5A, 0x40, 0x77, 0x00]),
            rec([0x30, 0x80, 0x00, 0x8D, 0x7F, 0x40, 0x77, 0x00]), // erased note
            rec([0x20, 0x8E, 0x93, 0x01, 0x02, 0x07, 0x64, 0x03]), // control, odd bytes
            rec([0x10, 0x80, 0, 0, 0, 0, 0, 0xFF]),                // marker
            rec([0x7F, 0x7F, 0, 0, 0x7F, 0x40, 0x10, 0]),          // 0x7F: not a note here
            rec([0x05, END, 0x01, 0, 0, 0, 0, 0x02]),
            rec([0x01, 0x09, 0x08, 0x07, 0x09, 0x00, 0x01, 0x05]),
            rec([0xAA; 8]),
        ]
        .concat();
        let p = Pattern::parse(&bytes).unwrap();
        assert_eq!(p.events.len(), 5);
        assert!(matches!(
            p.events[2],
            Event::Control {
                channel: 3,
                controller: 7,
                value: 0x64,
                flags: 0x90,
                unknown: [1, 2, 3],
                ..
            }
        ));
        assert_eq!(p.to_bytes().unwrap(), bytes);
    }

    #[test]
    fn keeps_fillers_from_earlier_takes() {
        // A marker splits a 255-tick filler run: the stored filler positions, not a
        // fresh greedy layout, reproduce the file.
        let bytes = [
            rec([0xFF, 0x2F, 0x00, 0x00, 0x7F, 0x40, 0x10, 0x00]),
            rec([0x6E, 0x80, 0, 0, 0, 0, 0, 0]),
            rec([0x91, 0x80, 0, 0, 0, 0, 0, 0xFF]),
            rec([0x80, 0x80, 0, 0, 0, 0, 0, 0]),
            rec([0x00, END, 0, 0, 0, 0, 0, 0]),
            rec([0x01, 0, 0, 0, 0, 0x80, 0x01, 0x01]),
        ]
        .concat();
        let p = Pattern::parse(&bytes).unwrap();
        assert_eq!(p.fillers, vec![255, 510]);
        assert_eq!(p.to_bytes().unwrap(), bytes);

        let mut fresh = p.clone();
        fresh.fillers.clear();
        let greedy = fresh.to_bytes().unwrap();
        assert_ne!(greedy, bytes);
        assert_eq!(Pattern::parse(&greedy).unwrap().events, p.events);
    }

    #[test]
    fn builds_what_the_unit_writes() {
        let mut p = Pattern::new(1, 4).unwrap();
        assert_eq!(p.length, 1920);
        p.add_note(NewNote::new(pad("A1"), 600, 120, 127)).unwrap();
        p.add_note(NewNote::new(pad("J16"), 0, 60, 90)).unwrap();
        p.add_note(NewNote {
            pitch: 0x8D,
            ..NewNote::new(pad("F1"), 600, 5000, 100)
        })
        .unwrap();
        let expected = [
            rec([0xFF, 0x7E, 0x01, 0x00, 90, 0x40, 60, 0]), // J16 at 0
            rec([0xFF, 0x80, 0, 0, 0, 0, 0, 0]),
            rec([0x5A, 0x80, 0, 0, 0, 0, 0, 0]),
            rec([0x00, 0x2F, 0x00, 0x00, 127, 0x40, 120, 0]), // A1 at 600
            rec([0xFF, 0x2F, 0x01, 0x8D, 100, 0x40, 0x28, 0x05]), // F1, gate clipped to 1320
            rec([0xFF, 0x80, 0, 0, 0, 0, 0, 0]),
            rec([0xFF, 0x80, 0, 0, 0, 0, 0, 0]),
            rec([0xFF, 0x80, 0, 0, 0, 0, 0, 0]),
            rec([0xFF, 0x80, 0, 0, 0, 0, 0, 0]),
            rec([0x2D, 0x80, 0, 0, 0, 0, 0, 0]),
            rec([0x00, END, 0, 0, 0, 0, 0, 0]),
            rec([0x01, 0, 0, 0, 0, 0x80, 0x01, 0x01]),
        ]
        .concat();
        let bytes = p.to_bytes().unwrap();
        assert_eq!(bytes, expected);
        assert_eq!(Pattern::parse(&bytes).unwrap().events, p.events);
    }

    #[test]
    fn leading_filler_and_empty_pattern() {
        let mut p = Pattern::new(1, 3).unwrap();
        assert_eq!(p.length, 1440);
        let empty = p.to_bytes().unwrap();
        assert_eq!(empty.len(), 8 * (6 + 2));
        assert_eq!(&empty[40..48], &[0xA5, 0x80, 0, 0, 0, 0, 0, 0]); // 5 × 255 + 165
        assert_eq!(&empty[56..], &[1, 0, 0, 0, 3, 0x80, 1, 1]);

        p.add_note(NewNote::new(pad("B2"), 8, 1, 127)).unwrap();
        let bytes = p.to_bytes().unwrap();
        assert_eq!(
            &bytes[..16],
            &[8, 0x80, 0, 0, 0, 0, 0, 0, 0xFF, 0x40, 0, 0, 127, 0x40, 1, 0]
        );
        assert_eq!(
            Pattern::parse(&bytes).unwrap(),
            Pattern {
                fillers: vec![0, 263, 518, 773, 1028, 1283],
                ..p
            }
        );
    }

    #[test]
    fn rejects_bad_notes_and_signatures() {
        assert!(Pattern::new(0, 4).is_err());
        assert!(Pattern::new(4, 8).is_err());
        let mut p = Pattern::new(1, 4).unwrap();
        assert!(p.add_note(NewNote::new(pad("A1"), 1920, 10, 127)).is_err());
        assert!(p.add_note(NewNote::new(pad("A1"), 0, 0, 127)).is_err());
        assert!(p.add_note(NewNote::new(pad("A1"), 0, 10, 0)).is_err());
        assert!(p.add_note(NewNote::new(pad("A1"), 0, 10, 128)).is_err());
    }

    fn edits(p: &Pattern, ids: bool) -> Vec<NoteEdit> {
        p.notes()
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
            .collect()
    }

    /// Moved, resized and copied notes keep their pitch when the editor passes it along
    /// without saying which note they came from.
    #[test]
    fn extra_fields_travel_with_the_note() {
        let mut p = Pattern::new(1, 4).unwrap();
        for (tick, pitch) in [(0, 0x8D), (0, 0x90), (480, 0)] {
            p.add_note(NewNote {
                pitch,
                ..NewNote::new(pad("C8"), tick, 120, 127)
            })
            .unwrap();
        }
        let at = |tick, pitch| NoteEdit {
            source: None,
            tick,
            pad: pad("C8"),
            velocity: 127,
            length: 120,
            extra: Some(NoteExtra {
                pitch,
                off_velocity: 0x2E,
                flags: 0x40,
            }),
        };
        let pitches = |p: &Pattern| -> Vec<(u32, u8, u8, u8)> {
            let p = Pattern::parse(&p.to_bytes().unwrap()).unwrap();
            p.notes()
                .map(|e| match *e {
                    Event::Note {
                        tick,
                        pitch,
                        off_velocity,
                        flags,
                        ..
                    } => (tick, pitch, off_velocity, flags),
                    _ => unreachable!(),
                })
                .collect()
        };
        // The 0x90 note moved to 240, the 0x8D one copied to 960.
        let edited = p.with_notes(&[at(240, 0x90), at(0, 0x8D), at(960, 0x8D)]).unwrap();
        assert_eq!(
            pitches(&edited),
            [
                (0, 0x8D, 0x2E, 0x40),
                (240, 0x90, 0x2E, 0x40),
                (960, 0x8D, 0x2E, 0x40)
            ]
        );
        // Two notes alike but for their pitch are told apart.
        let only = NoteEdit {
            extra: Some(NoteExtra {
                pitch: 0x90,
                off_velocity: DEFAULT_OFF_VELOCITY,
                flags: 0,
            }),
            ..at(0, 0)
        };
        assert_eq!(
            pitches(&p.with_notes(&[only]).unwrap()),
            [(0, 0x90, DEFAULT_OFF_VELOCITY, 0)]
        );
    }

    #[test]
    fn editing_notes_keeps_what_the_editor_does_not_see() {
        let bytes = [
            rec([0x00, 0x56, 0x40, 0x8D, 0x7F, 0x2E, 0x77, 0x00]), // C8, pitched, flag
            rec([0x00, 0x8E, 0x02, 0, 0, 0x07, 0x64, 0]),          // control
            rec([0x00, 0x56, 0x00, 0x00, 0x50, 0x40, 0x10, 0x00]), // C8 again, plain
            rec([0x40, 0x80, 0x00, 0x8D, 0x7F, 0x40, 0x77, 0x00]), // erased note, +64
            rec([0x40, 0x2F, 0x00, 0x00, 0x7F, 0x40, 0x10, 0x00]), // A1 at 64
            rec([0x00, END, 0, 0, 0, 0, 0, 0]),
            rec([0x01, 0, 0, 0, 0, 0x80, 0x01, 0x01]),
        ]
        .concat();
        let p = Pattern::parse(&bytes).unwrap();
        for ids in [false, true] {
            let same = p.with_notes(&edits(&p, ids)).unwrap();
            assert_eq!(same.to_bytes().unwrap(), bytes);
        }

        // Swap the two C8 notes in the editor's list and change the first one's velocity:
        // its pitch, off velocity and flag stay; the order on tick 0 is kept.
        let mut e = edits(&p, false);
        e.swap(0, 1);
        e[1] = NoteEdit {
            source: Some(0),
            velocity: 99,
            ..e[1]
        };
        // Move A1 to tick 10 and add a new D1 there.
        e[2].tick = 10;
        e.push(NoteEdit {
            source: None,
            tick: 10,
            pad: pad("D1"),
            velocity: 127,
            length: 500,
            extra: None,
        });
        let edited = p.with_notes(&e).unwrap();
        assert_eq!(
            edited.events[0],
            Event::Note {
                tick: 0,
                pad: pad("C8"),
                pitch: 0x8D,
                velocity: 99,
                off_velocity: 0x2E,
                length: 0x77,
                flags: 0x40,
            }
        );
        assert!(matches!(edited.events[1], Event::Control { .. }));
        assert!(matches!(
            edited.events[2],
            Event::Note { velocity: 0x50, .. }
        ));
        assert!(matches!(edited.events[3], Event::NoOp { tick: 0, .. }));
        assert!(matches!(edited.events[4], Event::Note { tick: 10, .. }));
        assert_eq!(
            edited.events[5],
            Event::Note {
                tick: 10,
                pad: pad("D1"),
                pitch: 0,
                velocity: 127,
                off_velocity: DEFAULT_OFF_VELOCITY,
                length: 118, // cut at the end (tick 128)
                flags: 0,
            }
        );
        assert_eq!(edited.events.len(), 6);
        assert_eq!(
            Pattern::parse(&edited.to_bytes().unwrap()).unwrap().events,
            edited.events
        );

        // Deleting every note keeps the rest.
        let bare = p.with_notes(&[]).unwrap();
        assert_eq!(bare.events.len(), 2);

        let twice = [e[1], e[1]];
        assert!(p.with_notes(&twice).is_err());
        let late = NoteEdit { tick: 128, ..e[3] };
        assert!(p.with_notes(&[late]).is_err());
    }

    #[test]
    fn reshaping_moves_the_end_and_the_trailer() {
        let mut p = Pattern::new(2, 4).unwrap();
        p.add_note(NewNote::new(pad("A1"), 0, 3000, 100)).unwrap();
        p.add_note(NewNote::new(pad("A2"), 2000, 120, 100)).unwrap();

        // Same shape: untouched, so odd files keep their exact bytes.
        assert_eq!(p.with_shape(2, 4).unwrap(), p);

        let short = p.with_shape(1, 4).unwrap();
        assert_eq!(short.length, 1920);
        let t = short.trailer.unwrap();
        assert_eq!((t.bars, t.bytes_5_6, t.beats_per_bar()), (1, [0x80, 1], 4));
        // A2 started after the new end; A1's gate is cut at it.
        assert_eq!(short.notes().count(), 1);
        assert!(matches!(short.events[0], Event::Note { length: 1920, .. }));
        let bytes = short.to_bytes().unwrap();
        let back = Pattern::parse(&bytes).unwrap();
        assert_eq!((back.length, back.trailer), (1920, short.trailer));
        assert_eq!(back.to_bytes().unwrap(), bytes);

        let waltz = p.with_shape(3, 3).unwrap();
        assert_eq!(waltz.length, 4320);
        assert_eq!(waltz.beats_per_bar(), Some(3));
        assert_eq!(waltz.notes().count(), 2);

        // An imported-style trailer keeps its `00 01` bytes.
        let mut imported = p.clone();
        imported.trailer.as_mut().unwrap().bytes_5_6 = [0x00, 0x01];
        assert_eq!(imported.with_shape(4, 4).unwrap().trailer.unwrap().bytes_5_6, [0x00, 0x01]);

        let mut bare = p.clone();
        bare.trailer = None;
        assert_eq!(bare.with_shape(1, 4).unwrap().length, 1920);
        assert!(bare.with_shape(2, 3).is_err());
        assert!(p.with_shape(0, 4).is_err());
        assert!(p.with_shape(2, 8).is_err());
    }
}
