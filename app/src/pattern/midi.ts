// Plays the editor's notes on the SP-404MKII over USB MIDI (app/src-tauri/src/midi.rs).
// The transport hands notes out up to 100 ms early; each scheduler run's notes go to the
// backend in one call, with their delays measured just before it.
import { api } from "../api";
import { notify } from "../store";
import type { NoteSink } from "./transport";

export function createMidiSink(enabled: () => boolean): NoteSink {
  let pending: { pad: number; velocity: number; at: number; lengthMs: number }[] = [];
  /** After a failure, stay quiet until the next stop, so a missing port warns once. */
  let failed = false;

  function flush() {
    const now = performance.now();
    const notes = pending.map((n) => ({ pad: n.pad, velocity: n.velocity, delayMs: n.at - now, lengthMs: n.lengthMs }));
    pending = [];
    api.midiNotes(notes).catch((e) => {
      if (failed) return;
      failed = true;
      notify(`Can't play the pattern on the SP-404MKII: ${e}`);
    });
  }

  return {
    onNote(pad, bank, velocity, at, lengthMs) {
      if (!enabled() || failed) return;
      if (!pending.length) queueMicrotask(flush);
      pending.push({ pad: bank * 16 + pad, velocity, at, lengthMs });
    },
    allNotesOff() {
      pending = [];
      failed = false;
      api.midiAllOff().catch(() => {});
    },
  };
}

/** One sink that passes every call on to each of `sinks`. */
export function fanOut(...sinks: NoteSink[]): NoteSink {
  return {
    onNote: (...args) => sinks.forEach((s) => s.onNote(...args)),
    allNotesOff: () => sinks.forEach((s) => s.allNotesOff?.()),
  };
}
