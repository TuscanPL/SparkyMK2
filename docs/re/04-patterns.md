# Patterns: file format, SMF export, device rendering

Status: **draft**. Sources:
- **[F]** the 12 pattern files of a project export;
- **[C]** the official app's pattern code (facts only, see clean-room.md);
- **[W]** a capture of the app exporting pattern A1 as SMF, MULTIPAD and Bounce (firmware 5.52);
- **[B]** the 194 pattern files of a full card backup (2026-09-14, 16 projects). Project 01
  holds 144 of them and differs from the rest in ways that suggest it was imported rather
  than recorded on the unit (see "Two kinds of file" below); the other 50 are recordings.

## `PTN/PTNnnnnn.BIN`

`nnnnn` = pattern index + 1 (A1 = `00001`, J16 = `00160`). The file is a sequence of 8-byte
records. The last two records are an end record and a trailer.

| Byte | Content |
|---|---|
| 0 | u8 delta: ticks from **this** record to the next one. An event's time is the sum of byte 0 over all earlier records. **[C][F]** |
| 1 | record type (below) |
| 2 | low nibble: pad group, 0 = banks A–E, 1 = banks F–J **[C]**. Bit `0x40` also appears on some notes (61 of 1982 recorded notes, none in project 01); the app ignores it; meaning unknown **[F][B]** |
| 3 | 0 = plain note. Otherwise a pitched (chromatic) note: `13 + semitones`, with bit 7 set for a note that shares the pad's one voice (Mono, Legato) and clear for a Poly one. So `0x8D` is the sample's own pitch, `0x81`–`0x99` are −12 to +12, and `0x0D` is the sample's own pitch in Poly. Poly was read from chords recorded on the unit with C13 set to Poly (`0D`, `0F`, `12` overlapping). With bit 7 set, a later note cuts the earlier one even on a Poly pad, and only the last of a chord on one tick sounds (two pads bounced, fw 5.52). Measured by bouncing a pattern with 0, +1, +3, +7, +12, −12 and −6 (fw 5.52): on a pad with Vinyl on, the note is the sample played at 2^(semitones/12) speed with linear interpolation (correlation 0.998–1.000 with our own resampling). Not measured with Vinyl off. Plain and pitched notes on one pad play as separate voices: a C8 note with `0x8D` and a later plain one overlapped, while two plain ones cut each other off (by ear, fw 5.52) |
| 4 | note-on velocity, 1–127. 127 on 94 % of recorded notes; project 01 uses the whole range **[C][F][B]** |
| 5 | note-off velocity. 64 on every recorded note; project 01 also has 0, 46 and 81 **[C][F][B]** |
| 6–7 | u16 LE gate length in ticks **[C]** |

**Record types (byte 1)** **[C]**:

| Value | Meaning |
|---|---|
| `0x2F`–`0x7F` | note on pad `0x2F` + bank-within-group × 16 + (pad − 1); A1 = `0x2F`, E16 = `0x7E`; with group 1, F1 = `0x2F`. `0x7F` (pad 81 of a group) is never written **[B]**; SparkyMK2 keeps it as an unknown record |
| `0x8C` | end of events; the next record is the trailer |
| `0x8E` | control change: byte 2 = MIDI channel, byte 5 = controller, byte 6 = value |
| other ≥ `0x80` | no event; only advances time |

- **Resolution:** 480 ticks per quarter note **[C]**. The end tick is the trailer's bar
  count × beats × 480 on 191 of 194 files; three edited recordings end a little later
  (4 bars ending at 7909, 8 bars at 15555) **[F][B]**.
- **First record** is always on tick 0. A pattern whose first note is later starts with a
  filler (seen: `08 80 00 00 00 00 00 00` before a note on tick 8) **[B]**.
- **Time filler:** records `xx 80 00 00 00 00 00 00` pad gaps longer than 255 ticks **[F]**.
  On a fresh layout they are greedy: the record before the gap gets delta 255, each
  filler 255, the last one the remainder. 165 of 194 files are laid out exactly so **[B]**.
  The rest carry the layout of earlier takes: fillers stay where they were when a marker
  is inserted into a gap (it splits a filler's delta) or a note is erased, so filler
  positions cannot be derived from the events and a byte-exact writer must keep them.
  No filler has delta 0, and a filler on the same tick as an event always comes after it.
- **Unexplained no-op records** **[F][B]**, all ignored by the app:
  - Erased notes, probably: type `0x80` with the note's bytes 3–7 still in place, byte 2
    cleared, e.g. `xx 80 00 8D 7F 40 77 00`. 218 in recordings, none in project 01; 86 of
    them duplicate a real note on the same tick (an overdubbed pass?).
  - `xx 80 00 00 00 00 00 FF` ("marker"): 0 to 5 per recording (46 of 50 have one), none
    in project 01. Meaning unknown; inserted after the filler layout was made.
  - No control (`0x8E`) record appears in any file.
- **Same-tick order** follows no pad order (both ascending and descending occur) **[B]**.
- **Gates** are 1 to 30720 ticks and never run past the end tick **[B]**.

**Trailer** (8 bytes after the `0x8C` record):

| Byte | Content |
|---|---|
| 0 | length in bars: 1, 2, 4, 8 and 16 seen; agrees with the end tick (above) **[F][B]** |
| 1–3 | 0 in every file **[B]** |
| 4 | time signature: 0 = 4/4, 1 = 1/4, 2 = 2/4, 3 = 3/4, 4 = 5/4, 5 = 6/4, 6 = 7/4; 7 or more is treated as 4/4 **[C]**. Only 0 seen **[B]** |
| 5, 6 | `80 <bars>` in every recording, `00 01` in every file of project 01; unused by the app **[C][B]** |
| 7 | must be non-zero or the app refuses the file; 1 in every file **[C][B]** |

The end record is `00 8C 00 00 00 00 00 00` in every file, and nothing follows the trailer
**[B]**. The maximum bar count is not known: the byte allows 255, the longest file seen
has 16 bars, and neither the app code nor a capture shows a limit.

**Two kinds of file [B].** The 50 recordings (projects 03–16) and the 144 files of
project 01 differ: project 01 has no pitched notes, no `0x40` flags, no no-op records, no
markers, all-greedy fillers, unquantised velocities, MIDI-style off velocities (0, 46, 81)
and trailer bytes `00 01`. That looks like a MIDI import by some tool, but which tool wrote
it is not known. The unit plays both.

### Writing patterns (SparkyMK2)

`Pattern::parse` keeps every byte: unknown note and control bytes, no-op records (as
`Event::NoOp`), filler positions, trailer, end record and anything after the trailer, so
`to_bytes` reproduces all 194 backup files byte for byte. `Pattern::with_notes` applies
an editor's note list onto a parsed pattern without losing what the editor does not show.

A pattern built from scratch (`Pattern::new`, `add_note`, SMF import) is written as a
recording on the unit looks. These are assumptions taken from **[B]**, not from the unit
being seen to accept such a file:
- trailer `bars 00 00 00 ts 80 bars 01`, the recordings' form (project 01's `00 01` would
  likely work too);
- end tick = bars × beats × 480;
- notes: off velocity 64, no `0x40` flag, byte 3 = 0 unless a pitch is given; gate cut at
  the pattern end; same-tick notes in the order given;
- greedy fillers, a leading filler when nothing is on tick 0, no markers or no-op records,
  zero end record. An empty pattern is all fillers (never seen; the unit may delete the
  file instead);
- control records, if imported, have bytes 3, 4 and 7 and the high nibble of byte 2 zero.
  No real control record has been seen, so this is a guess.

### Loading a written pattern onto the unit

The unit keeps the current project's patterns in memory, so a file written into the
current project's `PTN/` is not heard until the project is loaded again. Verified on a
scratch slot (fw 5.52):
- **Switching away and back loads new files.** With another project current, a byte-for-byte
  copy of `PTN00001.BIN` written as `PTN00013.BIN` played on the unit as A13, sounding the
  same as A1, after selecting the project again.
- **Switching keeps edits made on the unit.** A pad level changed on the unit and not saved
  (A5 level 26) was still 26 after switching to another project and back, and the project's
  `PADCONF.BIN` read 26 while the other project was current. Reloading the *current*
  project (`B1` with its own number) is different: it drops such edits.

So the editor saves a pattern by selecting another project, writing the file, and
selecting the original project again. Playback on the unit stops during the switch.

## `PTN/PATTERNCHAIN_nn.CHN`

XML, not parsed by the app **[C]**. A project has up to 16 chains of up to 16 patterns each
(Roland's manual). `nn` counts from 0: project 01 has `00` to `08`, one for each of its first
nine banks **[F]**. `nn` 00 is chain 1 on the unit's screen (HOLD + pad 1), `01` chain 2, and so
on: a chain written as `PATTERNCHAIN_01.CHN` played on the unit as chain 2, in the file's order
and with a repeated pattern, verified on fw 5.52, 2026-12-24.

```xml
<?xml version="1.0"?>
<ROLAND_SP404MKII_PATTERN_CHAIN>
	<REPEAT VALUE="All"/>      <!-- All or Off; the unit also has Current, spelling not seen -->
	<CURRENT VALUE="0"/>       <!-- probably the cursor: below the number of patterns, -1 when empty -->
	<PTN NUMBER="0"/>          <!-- pattern slot from 0 (A1), repeats allowed, in play order -->
	…
</ROLAND_SP404MKII_PATTERN_CHAIN>
```

Pattern numbers count from 0 here, but from 1 in the `PTNnnnnn.BIN` names. In all 15 chains of
the backups every number points at an existing pattern when counted from 0; counted from 1, 5 of
them would use patterns the project doesn't have **[F]**.

**Clearing a chain** (fw 5.52, 2026-12-24). When the last pattern of a chain is removed, the
unit does not delete the file. It writes one with no patterns:

```xml
<?xml version="1.0"?>
<ROLAND_SP404MKII_PATTERN_CHAIN>
	<REPEAT VALUE="Off"/>
	<CURRENT VALUE="-1"/>
</ROLAND_SP404MKII_PATTERN_CHAIN>
```

- Deleting the file is not enough. The unit keeps the chain it holds, even across a project
  switch, and writes it back to the card later. So the editor deletes a chain by writing this
  empty file while another project is selected.
- An empty chain's pad stays lit in chain select, even after a project switch. That happens
  with a chain cleared by hand too, so it is how the unit shows any chain file.
- The unit rewrote a written empty chain with `CURRENT 0` as `CURRENT -1`.
- The spelling of REPEAT Current in the file is still unseen.

## Export as SMF (host side)

The app reads `PTNnnnnn.BIN` over the file API between `FB 00 00` and `FC 00 00` and
converts it locally **[W][C]**.

- **Output:** `EXPORT PATTERN/Proj<P>_PTN_BANK_<L>-<nn>.MID`.
  - P = project number, L = bank letter, nn = pad number, zero-padded to 2 digits.
- **File layout:** format 0, one track, division 480.
- **Tempo:** `FF 51 03` at tick 0, from the **pattern's bank tempo** (global parameter
  `21 + bank`). Microseconds per quarter = truncate(60,000,000 / (tempo / 100)).
  - Project tempo and Tempo Select are ignored.
- **Time signature:** `FF 58 04 nn 02 01 60` (nn = numerator from the trailer,
  denominator always 4). Written at tick 0 after any tick-0 notes, and again at the end
  tick.
- **Channel** = bank row within its group + 5 × group, so banks A–J map to MIDI channels
  1–10.
- **Note** = 36 + T[pad − 1], with T = `12 13 14 15 8 9 10 11 4 5 6 7 0 1 2 3`. Pad 13 is
  36 and pad 1 is 48.
- **Plain note:** note-on (velocity = byte 4) at t, note-off (velocity = byte 5) at
  t + gate.
- **Pitched note:** additionally, polyphonic aftertouch `An note v` at t and at t + gate.
  - v = (64 if bit 7 of byte 3 is set, else 0) + (byte 3 & `0x7F`), masked to 7 bits.
  - The note number itself is not transposed.
- **Control change record:** `Bn controller value` at t.
- Events on the same tick keep file order.

## Import from SMF (SparkyMK2, host side)

`smf::to_pattern` inverts the export above; pattern → SMF → pattern gives back every note
(tick, pad, pitch, velocities, gate) of all 194 backup files, and the bars and time
signature.
- Format 0 or 1 (tracks merged), any PPQ division, rescaled to 480 with rounding. SMPTE
  division and format 2 are refused.
- Channels 1–10 → banks A–J, note 36 + T[pad − 1] → pad; other notes are counted and
  skipped.
- A polyphonic aftertouch on a note-on's tick sets its pitch byte: v ≥ 64 → `0x80 | (v − 64)`,
  else v. This inverts every pitch value seen (all have a low part below 64).
- A note-on with velocity 0 is a note-off with velocity 64. A note-off closes the oldest
  open note on its key; notes still open are closed at the end.
- Time signature n/2^d becomes n × 4 / 2^d beats if that is a whole number 1–7 (6/8 → 3/4),
  else the caller must choose. Bars = whole bars up to the end of track, unless given.
- The first tempo becomes the bank tempo (BPM × 100, rounded); the pattern file has none.
  Later tempo changes are counted and ignored: positions stay in beats.
- Notes starting at or after the end are dropped, gates cut at the end; both counted.
- Control changes are imported only on request.

## MULTIPAD and Bounce (device renders)

Both exist only while connected. The device renders the audio in real time and **writes
the WAV to the host** through the file API, in the reverse direction.

| Request | Reply | Meaning |
|---|---|---|
| short `B7 ptn:u16` | long `37 ptn:u16 count:u8 nbytes:u8 bitmap[nbytes]` | pads used by a pattern: bit i = pad index i, LSB first. Pattern A1 using only C8 gave count 1, 20 bytes, `0x80` in byte 4 **[W]** |
| short `B8 ptn:u16 op:u16 [h:u16]` | short `38 ptn:u16 op:u16` | render control. `op`: 1000 begin, 1001 end, 1003 bounce, 0–159 render that pad (MULTIPAD). `h` = host file handle the device writes to **[C][W]** |
| (device) long `39 ptn:u16 op:u16 h:u16 result:u16` | — | render finished; result 0 = ok, 1002 = failure **[C][W]** |

- **Bounce sequence [W]:**
  1. `FB 00 00`, `B8 1000`, `FB 00 00`, `B8 1003`.
  2. About 11 s of rendering, during which the device reports progress in global parameter
     `86`.
  3. The device streams the WAV.
  4. `39 … result 0`, then `B8 1001`, `FC 00 00`.
- **MULTIPAD sequence [C]:** `B7`, `B8 1000`; then for each used pad: open a local file,
  `B8 pad h`, wait for `39`; finally `B8 1001`.
  - In the capture the app sent only `B8 1000` / `B8 1001`, no per-pad render. Why is not
    known.
  - SparkyMK2 sent `B8 1000`, `B8 pad 0`, `B8 1001` for each pad of pattern A3. The device
    rendered and wrote a full-length WAV per pad (7 pads, 512,000 frames each).
- **Keep polling during a render.** The device pauses when the host sends nothing for
  about 3.5 s: progress stopped at 22 % and no WAV followed. The app polls `FE 66 00`
  every 500 ms throughout, and with that polling the render completes.
- **Device-to-host file writes:** channel 6, device → host, same SysEx framing as host
  requests.
  - `F0 41 7A 03 06 h(5) len(5, flag 0x40) data F7`: write.
  - `F0 41 7A 03 07 h(5) offset(5) 00 F7`: seek.
  - The host answers each with `F0 41 7A 7C 00 F7`, then `F0 41 7A 7A result(5) extra(5) F7`.
    The result is the byte count (write) or the new offset (seek); extra = −1.
  - The device wrote a 12-byte `RIFF…WAVE` header, then seeked and wrote `fmt ` (PCM,
    2 channels) and `data` chunks, then the audio in 20480-byte chunks.
  - For a 4-bar pattern at 90 BPM: 2,048,000 bytes = 512,000 stereo frames.
- **Output names [C]:**
  - Bounce: `EXPORT SAMPLE/<project name>_<L>-<n>_BOUNCE.WAV` (project name
    space-padded).
  - MULTIPAD: `EXPORT SAMPLE/MULTIPAD/<project>/PTN_<L>-<n>/<L>-<pad>-<sample name>.WAV`.

## Other pattern commands

- `AB ptn:u16` → `2B ptn:u16 exists 00`: pattern exists (01-transport.md).
- `AD`, `AE`, `AF`, `B0` are sent by other pattern actions; not decoded yet.

## Legato pads

Measured on fw 5.52, 2026-12-15, by bouncing a pattern with C13 (Gate off, Vinyl on) set to
Legato and matching it against the sample:

- A chromatic note (bit 7 set) that comes while the pad still sounds does not restart the sample, even if
  the two notes do not overlap. The sample plays on from where it is, at the new pitch.
- The pitch jumps, in 2 ms at most, for steps of 2 to 24 semitones, up and down. There is no
  slide in a bounced pattern.
- Played by hand in chromatic mode (recorded over USB, 13 changes of 1 to 9 semitones, up and
  down), the sample also plays on and the pitch changes within about 10 ms.
- The jump comes late, and by a varying amount: 42–124 ms after the note's tick over eight jumps
  (42, 57, 58, 62, 80, 86, 100, 124). The app uses a fixed 60 ms.
- Once the sample has run out, the next note starts it again.
- Four separate notes recorded on the unit with C13 on Legato (gaps of 345–456 ticks) are stored
  like any Mono note: bit 7 set, nothing else marked.
- Three overlapping Legato notes recorded on the unit have bit 7 set, gates that overlap, and bit
  `0x40` of byte 2 set on all three. The bit does not cause a slide: the pattern bounced as
  recorded, and a copy with the bit cleared, both jump. Notes written with the bit over wide steps
  jump too. Plain notes far from any other on the pad also have it, so its meaning is still unknown.

## Playing a pitch live

Measured on fw 5.52, 2026-12-15:

- MIDI channel 16, notes 36–60, was silent with the unit in its normal mode (tried on C13 and
  C15). It needs chromatic mode, which is switched on by hand (Shift + pad 4).
- Pitch Coarse (`73`) had no effect on a pad with Vinyl on.
- So the app plays pitched notes itself (`app/src-tauri/src/keys.rs`).
