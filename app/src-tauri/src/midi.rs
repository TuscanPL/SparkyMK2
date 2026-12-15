//! MIDI output to the SP-404MKII, so the pattern editor's playhead plays the unit's pads.
//!
//! The unit plays notes on its USB MIDI port even while the app holds the serial port,
//! but its status poll does not report pads played this way, so the editor keeps its
//! own clock (app/src/pattern/transport.ts) and hands notes over up to ~100 ms early,
//! each with its delay. A worker thread owns the port and sends every note-on and
//! note-off on time.
//!
//! Map (verified by ear on 2026-11-26): bank A–J is channel 1–10, and pad n of a bank is
//! note 36 + `PAD_NOTE[n - 1]`, which runs bottom row to top like the unit's pads.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::sync::Mutex;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use midir::{MidiOutput, MidiOutputConnection};
use serde::Deserialize;
use sp404_proto::{PadIndex, params::Target};
use tauri::{AppHandle, Manager, State};

use crate::AppState;
use crate::commands::{CmdResult, with_device};

const NOTE_BASE: u8 = 36;
const PAD_NOTE: [u8; 16] = [12, 13, 14, 15, 8, 9, 10, 11, 4, 5, 6, 7, 0, 1, 2, 3];
/// Part of the unit's MIDI port name on every platform.
const PORT_MATCH: &str = "SP-404";
/// Longest gate sent, so a stuck note-off can't hold a pad for minutes.
const MAX_GATE: Duration = Duration::from_secs(30);

/// Gate, as a pad parameter.
const GATE: u8 = 0x6A;
/// Time the unit needs between the steps of [`midi_cut`]: without it, the cut is missed.
const CUT_GAP: Duration = Duration::from_millis(20);

/// (channel 0–9, note) for a pad.
fn key(pad: PadIndex) -> (u8, u8) {
    (pad.bank() as u8, NOTE_BASE + PAD_NOTE[usize::from(pad.pad())])
}

/// A note from the editor.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MidiNote {
    /// Pad index, 0–159.
    pad: u16,
    velocity: u8,
    /// How long from now it should sound; negative or zero means now.
    delay_ms: f64,
    length_ms: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Event {
    On { key: (u8, u8), velocity: u8, gate: Duration },
    /// Only sent if `generation` is still the note sounding on `key`: a retrigger before it
    /// is due makes it stale.
    Off { key: (u8, u8), generation: u64 },
}

enum Cmd {
    Notes(Vec<(Instant, Event)>),
    AllOff,
}

/// The output worker, started on the first note.
#[derive(Default)]
pub struct MidiOut {
    worker: Mutex<Option<Sender<Cmd>>>,
}

impl MidiOut {
    fn send(&self, make: impl Fn() -> Cmd) -> CmdResult<()> {
        let mut worker = self.worker.lock().unwrap();
        if let Some(tx) = worker.as_ref()
            && tx.send(make()).is_ok()
        {
            return Ok(());
        }
        // No worker yet, or it stopped after a write error (unplugged): open the port again.
        let tx = spawn(open()?);
        let sent = tx.send(make()).map_err(|_| "the MIDI output stopped".to_string());
        *worker = Some(tx);
        sent
    }
}

fn open() -> CmdResult<MidiOutputConnection> {
    let out = MidiOutput::new("SparkyMK2").map_err(|e| format!("MIDI: {e}"))?;
    let port = out
        .ports()
        .into_iter()
        .find(|p| out.port_name(p).is_ok_and(|n| n.contains(PORT_MATCH)))
        .ok_or("the SP-404MKII's MIDI port was not found")?;
    let name = out.port_name(&port).unwrap_or_default();
    let conn = out
        .connect(&port, "pattern editor")
        .map_err(|e| format!("MIDI: could not open {name}: {e}"))?;
    log::info!("MIDI output open on {name}");
    Ok(conn)
}

fn spawn(mut conn: MidiOutputConnection) -> Sender<Cmd> {
    let (tx, rx) = mpsc::channel::<Cmd>();
    thread::Builder::new()
        .name("midi-out".into())
        .spawn(move || {
            let mut queue: BinaryHeap<Reverse<(Instant, u64, Event)>> = BinaryHeap::new();
            let mut sounding: HashMap<(u8, u8), u64> = HashMap::new();
            // Orders events due at the same instant by arrival, and numbers note-ons.
            let mut seq = 0u64;
            let send = |conn: &mut MidiOutputConnection, msg: [u8; 3]| conn.send(&msg).is_ok();
            let off = |(ch, note): (u8, u8)| [0x80 | ch, note, 0];
            'run: loop {
                let wait = queue.peek().map_or(Duration::from_secs(3600), |Reverse((t, ..))| {
                    t.saturating_duration_since(Instant::now())
                });
                match rx.recv_timeout(wait) {
                    Ok(Cmd::Notes(notes)) => {
                        for (at, event) in notes {
                            seq += 1;
                            queue.push(Reverse((at, seq, event)));
                        }
                    }
                    Ok(Cmd::AllOff) => {
                        queue.clear();
                        for (key, _) in sounding.drain() {
                            if !send(&mut conn, off(key)) {
                                break 'run;
                            }
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                let now = Instant::now();
                while queue.peek().is_some_and(|Reverse((t, ..))| *t <= now) {
                    let Reverse((at, _, event)) = queue.pop().unwrap();
                    let ok = match event {
                        Event::On { key, velocity, gate } => {
                            // A pad still sounding is released first, so the retrigger is heard.
                            let released = !sounding.contains_key(&key) || send(&mut conn, off(key));
                            seq += 1;
                            sounding.insert(key, seq);
                            queue.push(Reverse((at + gate, seq, Event::Off { key, generation: seq })));
                            released && send(&mut conn, [0x90 | key.0, key.1, velocity])
                        }
                        Event::Off { key, generation } => {
                            if sounding.get(&key) == Some(&generation) {
                                sounding.remove(&key);
                                send(&mut conn, off(key))
                            } else {
                                true
                            }
                        }
                    };
                    if !ok {
                        log::warn!("MIDI output: write failed, closing the port");
                        break 'run;
                    }
                }
            }
            for (key, _) in sounding.drain() {
                let _ = conn.send(&off(key));
            }
            conn.close();
        })
        .expect("spawn the MIDI output thread");
    tx
}

/// Play notes on the unit, each after its own delay.
#[tauri::command]
pub fn midi_notes(state: State<'_, MidiOut>, notes: Vec<MidiNote>) -> CmdResult<()> {
    let now = Instant::now();
    let events = notes
        .iter()
        .map(|n| {
            let delay = Duration::from_secs_f64(n.delay_ms.max(0.0) / 1000.0);
            let gate = Duration::from_secs_f64(n.length_ms.max(1.0) / 1000.0).min(MAX_GATE);
            Ok((
                now + delay,
                Event::On {
                    key: key(PadIndex::new(n.pad).ok_or(format!("no pad with index {}", n.pad))?),
                    velocity: n.velocity.clamp(1, 127),
                    gate,
                },
            ))
        })
        .collect::<CmdResult<Vec<_>>>()?;
    if events.is_empty() {
        return Ok(());
    }
    state.send(|| Cmd::Notes(events.clone()))
}

/// Drop notes not yet sent and release every pad still held.
#[tauri::command]
pub fn midi_all_off(state: State<'_, MidiOut>) -> CmdResult<()> {
    let worker = state.worker.lock().unwrap();
    if let Some(tx) = worker.as_ref() {
        let _ = tx.send(Cmd::AllOff);
    }
    Ok(())
}

/// Cut off Gate-off pads that ring on after their note-off, all at once. Each gets Gate on,
/// the quietest press, a release, and Gate off again; a note-off alone does not stop them,
/// nor does this without the gaps (measured by play position, fw 5.52). Pads with Gate on
/// are skipped: their note-off already stopped them. Only pass pads that can still be
/// sounding, as the press starts the others for a moment.
#[tauri::command]
pub async fn midi_cut(app: AppHandle, state: State<'_, AppState>, pads: Vec<u16>) -> CmdResult<()> {
    with_device(&state, move |dev| {
        let mut ringing = Vec::new();
        for pad in pads {
            let pad = PadIndex::new(pad).ok_or(format!("no pad with index {pad}"))?;
            if dev.pad_block(pad)?.param(GATE) == Some(0) {
                ringing.push(pad);
            }
        }
        if ringing.is_empty() {
            return Ok(());
        }
        let pressed = ringing
            .iter()
            .try_for_each(|&pad| dev.set_param(GATE, Target::Pad(pad), 1))
            .map_err(|e| e.to_string())
            .and_then(|()| {
                thread::sleep(CUT_GAP);
                let now = Instant::now();
                app.state::<MidiOut>().send(|| {
                    let press = |&pad| (now, Event::On { key: key(pad), velocity: 1, gate: CUT_GAP });
                    Cmd::Notes(ringing.iter().map(press).collect())
                })
            });
        if pressed.is_ok() {
            // The press and its release, then time for the unit to act on the release.
            thread::sleep(CUT_GAP * 3);
        }
        // Gate goes back off on every pad, even when a step failed.
        let mut restored = Ok(());
        for &pad in &ringing {
            restored = restored.and(dev.set_param(GATE, Target::Pad(pad), 0));
        }
        pressed?;
        Ok(restored?)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pads_map_to_bank_channels_and_bottom_up_notes() {
        let k = |name: &str| key(name.parse().unwrap());
        assert_eq!(k("A1"), (0, 48));
        assert_eq!(k("A13"), (0, 36));
        assert_eq!(k("A16"), (0, 39));
        assert_eq!(k("C5"), (2, 44));
        assert_eq!(k("J4"), (9, 51));
    }
}
