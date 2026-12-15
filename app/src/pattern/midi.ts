// Plays the editor's notes on the SP-404MKII over USB MIDI (app/src-tauri/src/midi.rs).
// The transport hands notes out up to 100 ms early; each scheduler run's notes go to the
// backend in one call, with their delays measured just before it.
import { api } from "../api";
import { playMs } from "../playRate";
import { notify } from "../store";
import type { NoteSink } from "./transport";

/** `route` says which pads play on the unit; the others play here (pattern/keys.ts). */
export function createMidiSink(enabled: () => boolean, route: (pad: number) => boolean): NoteSink {
  let pending: { pad: number; velocity: number; at: number; lengthMs: number }[] = [];
  /** After a failure, stay quiet until the next stop, so a missing port warns once. */
  let failed = false;
  /** When each pad was last hit: the latest hit already heard, then those still to come. */
  const hits = new Map<number, number[]>();
  /** Counts notes and stops, so a cut-off in progress gives way to either. */
  let turn = 0;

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

  function release() {
    turn++;
    pending = [];
    failed = false;
    return api.midiAllOff().catch(() => {});
  }

  /** Keep the latest hit at or before `now`, and later ones if `future`. */
  function prune(pad: number, now: number, future: boolean): number[] {
    const all = hits.get(pad) ?? [];
    const kept = [...all.filter((t) => t <= now).slice(-1), ...(future ? all.filter((t) => t > now) : [])];
    if (kept.length) hits.set(pad, kept);
    else hits.delete(pad);
    return kept;
  }

  /**
   * Cut off the pads whose sample should still be sounding. Gate-off pads ignore the
   * note-off, and cutting one that has already ended would play a click.
   */
  async function cutRinging() {
    const now = performance.now();
    for (const pad of [...hits.keys()]) prune(pad, now, false);
    const released = release();
    const mine = turn;
    await released;
    try {
      const ringing: number[] = [];
      for (const [pad, [at]] of [...hits]) {
        const detail = await api.padDetail(pad);
        if (turn !== mine) return;
        if (performance.now() - at < playMs(detail)) ringing.push(pad);
      }
      hits.clear();
      if (ringing.length) await api.midiCut(ringing);
    } catch (e) {
      notify(`Can't stop the pads on the SP-404MKII: ${e}`);
    }
  }

  return {
    onNote(pad, bank, velocity, at, lengthMs) {
      const index = bank * 16 + pad;
      if (!enabled() || failed || !route(index)) return;
      if (!pending.length) queueMicrotask(flush);
      pending.push({ pad: index, velocity, at, lengthMs });
      turn++;
      hits.set(index, [...prune(index, performance.now(), true), at]);
    },
    allNotesOff() {
      const now = performance.now();
      for (const pad of [...hits.keys()]) prune(pad, now, false);
      release();
    },
    silence() {
      cutRinging();
    },
  };
}

/** One sink that passes every call on to each of `sinks`. */
export function fanOut(...sinks: NoteSink[]): NoteSink {
  return {
    onNote: (...args) => sinks.forEach((s) => s.onNote(...args)),
    allNotesOff: () => sinks.forEach((s) => s.allNotesOff?.()),
    silence: () => sinks.forEach((s) => (s.silence ?? s.allNotesOff)?.()),
  };
}
