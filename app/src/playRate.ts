import type { PadDetail } from "./api";
import { store } from "./store";

/** Frames played per millisecond at normal speed. */
const NORMAL_RATE = 48;

/**
 * How fast the pad's play position moves, from its settings. Measured on the unit
 * (fw 5.52): with BPM Sync on, tempo ÷ pad BPM (the bank's or the project's tempo, as
 * Tempo Select says) and Time Stretch is ignored; with it off, Time Stretch %. Pitch
 * and Vinyl do not change it.
 */
export function playRate(d: PadDetail): number {
  const param = (name: string) => d.params.find((p) => p.name === name)?.value ?? 0;
  const st = store.status;
  if (param("bpm-sync") && st && param("bpm") > 0) {
    const tempo = st.usesProjectTempo ? st.projectTempo : (st.banks[Math.floor(d.index / 16)]?.tempo ?? 0);
    if (tempo > 0) return (NORMAL_RATE * tempo) / param("bpm");
  }
  return (NORMAL_RATE * (param("time-stretch") || 10000)) / 10000;
}

/** How long a hit on the pad sounds when nothing cuts it off, in ms; Infinity for a loop. */
export function playMs(d: PadDetail): number {
  if (!d.sample) return 0;
  const param = (name: string) => d.params.find((p) => p.name === name)?.value ?? 0;
  if (param("loop")) return Infinity;
  const passes = param("play-mode") >= 2 ? 2 : 1; // ping-pong comes back again
  return (passes * (d.sample.end - d.sample.start)) / playRate(d);
}
