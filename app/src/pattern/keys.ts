// Plays pitched notes on this computer (app/src-tauri/src/keys.rs). The unit cannot play
// a pad at another pitch live, but a pitched note is only the sample at another speed, so
// the app plays it itself, through the output chosen in Settings.
import { api, type KeyNote, type PadDetail } from "../api";
import { playRate } from "../playRate";
import { notify, store } from "../store";
import { isLegato, isPolyNote, param, semitones } from "./model";
import type { NoteSink } from "./transport";

/** Frames per millisecond at normal speed. */
const NORMAL_RATE = 48;

const two = (n: number) => String(n).padStart(2, "0");

export interface KeysSink extends NoteSink {
  /** Read a pad's sample and open the output ahead of the first note. */
  prepare(pad: number): Promise<boolean>;
}

/** `route` says which pads play here rather than on the unit. */
export function createKeysSink(
  enabled: () => boolean,
  route: (pad: number) => boolean,
  detail: (pad: number) => PadDetail | undefined,
): KeysSink {
  let pending: (Omit<KeyNote, "delayMs"> & { at: number })[] = [];
  const loads = new Map<string, Promise<boolean>>();
  const ready = new Set<string>();
  let failed = false;

  const output = () => store.prefs.audioOutput || null;
  const file = (pad: number) => ({
    path: `ROLAND/SP-404MKII/PROJECT_${two(store.status?.project ?? 0)}/SMPL/BANK${Math.floor(pad / 16) + 1}-${two((pad % 16) + 1)}.SMP`,
    size: store.pads[pad]?.fileSize ?? null,
  });
  const keyOf = (pad: number) => `${file(pad).path}:${file(pad).size}`;

  function fail(e: unknown) {
    if (failed) return;
    failed = true;
    notify(`Can't play the keys on this computer: ${e}`);
  }

  function prepare(pad: number): Promise<boolean> {
    const key = keyOf(pad);
    let load = loads.get(key);
    if (!load) {
      const { path, size } = file(pad);
      load = api
        .soundFetch("internal", path, size)
        .then(() => api.keysNotes([], output()))
        .then(() => {
          ready.add(key);
          return true;
        })
        .catch((e) => {
          loads.delete(key);
          fail(e);
          return false;
        });
      loads.set(key, load);
    }
    return load;
  }

  function flush() {
    const now = performance.now();
    const notes = pending.map(({ at, ...n }) => ({ ...n, delayMs: at - now }));
    pending = [];
    api.keysNotes(notes, output()).catch((e) => {
      // The backend lets go of samples it has not used for long: read them again.
      loads.clear();
      ready.clear();
      fail(e);
    });
  }

  return {
    prepare,
    onNote(pad, bank, velocity, at, lengthMs, pitch) {
      const index = bank * 16 + pad;
      const d = detail(index);
      if (!enabled() || !route(index) || !d?.sample) return;
      // Not read yet: it comes in on a later note rather than late.
      if (!ready.has(keyOf(index))) return void prepare(index);
      if (!pending.length) queueMicrotask(flush);
      const fixed = param(d, "mode-flags") & 1;
      pending.push({
        pad: index,
        ...file(index),
        semitones: semitones(pitch),
        speed: playRate(d) / NORMAL_RATE,
        gain: (param(d, "level") / 127) * (fixed ? 1 : velocity / 127),
        start: d.sample.start,
        end: d.sample.end,
        loopTop: d.sample.loopTop,
        looped: !!param(d, "loop"),
        reverse: param(d, "play-mode") === 1,
        gate: param(d, "gate") === 1,
        poly: isPolyNote(pitch),
        legato: isLegato(d) && !isPolyNote(pitch),
        at,
        lengthMs,
      });
    },
    allNotesOff() {
      pending = [];
      failed = false;
      api.keysOff(false).catch(() => {});
    },
    silence() {
      pending = [];
      failed = false;
      api.keysOff(true).catch(() => {});
    },
  };
}
