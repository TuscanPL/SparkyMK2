// The editor's own play clock. The unit reports no position for notes it is sent over
// MIDI, so the app keeps time itself: tempo × 480 PPQ from performance.now(). Notes go to
// a NoteSink: the editor lights rows and sends MIDI to the unit (pattern/midi.ts).
import { reactive } from "vue";
import { PPQ, type PatternDoc } from "./model";

/** Where due notes go. */
export interface NoteSink {
  /**
   * A note is due. `at` is the performance.now() time it should sound, up to LOOKAHEAD_MS
   * ahead of now, so an output can schedule it precisely; `lengthMs` is its gate, `pitch` its
   * stored pitch value.
   */
  onNote(pad: number, bank: number, velocity: number, at: number, lengthMs: number, pitch: number): void;
  /** Drop notes not yet due and release those held; one-shot samples may ring on. */
  allNotesOff?(): void;
  /** The user stopped playback: like allNotesOff, and cut off samples ringing on too. */
  silence?(): void;
}

/** How often the scheduler runs, and how far ahead of the clock it hands notes out. */
const TICK_MS = 25;
const LOOKAHEAD_MS = 100;

export interface Transport {
  /** Reactive: what the controls show. */
  readonly state: { playing: boolean; loop: boolean; bpm: number; /** Where play starts, and where the playhead returns on stop. */ cue: number };
  /** The playhead, in pattern ticks, right now. */
  position(): number;
  play(): void;
  stop(): void;
  toggle(): void;
  /** Move the playhead; while playing, play goes on from there. */
  seek(tick: number): void;
  setBpm(bpm: number): void;
  setLoop(loop: boolean): void;
  setSink(sink: NoteSink | null): void;
  dispose(): void;
}

/** `doc` is read on every scheduler run, so edits made while playing are heard. */
export function createTransport(doc: () => PatternDoc, bpm: number): Transport {
  const state = reactive({ playing: false, loop: true, bpm, cue: 0 });
  let sink: NoteSink | null = null;
  /** Clock anchor: at `time`, the playhead was at `tick` (unwrapped: counts past the end). */
  let anchor = { time: 0, tick: 0 };
  /** Unwrapped tick up to which notes have been handed out. */
  let scheduled = 0;
  let timer: number | undefined;
  /** Pattern length when play started or last ran; a change re-anchors the clock. */
  let lastLength = 0;

  const ticksPerMs = () => (state.bpm * PPQ) / 60_000;
  const unwrappedAt = (time: number) => anchor.tick + (time - anchor.time) * ticksPerMs();
  const timeOf = (unwrapped: number) => anchor.time + (unwrapped - anchor.tick) / ticksPerMs();

  function position(): number {
    if (!state.playing) return state.cue;
    const len = doc().lengthTicks;
    const t = unwrappedAt(performance.now());
    return state.loop ? t % len : Math.min(t, len);
  }

  /** Hand out every note between `scheduled` and the lookahead horizon. */
  function run() {
    const d = doc();
    const len = d.lengthTicks;
    const now = performance.now();
    if (len !== lastLength) {
      // The pattern got longer or shorter: carry on from the same place in it.
      const t = Math.min(unwrappedAt(now) % lastLength, len - 1);
      const ahead = scheduled - unwrappedAt(now);
      anchor = { time: now, tick: t };
      scheduled = t + ahead;
      lastLength = len;
    }
    const horizon = unwrappedAt(now + LOOKAHEAD_MS);
    const end = state.loop ? horizon : Math.min(horizon, len);
    const msPerTick = 1 / ticksPerMs();
    while (scheduled < end) {
      const cycle = Math.floor(scheduled / len);
      const base = cycle * len;
      const upto = Math.min(end, base + len);
      const from = scheduled - base;
      const to = upto - base;
      for (const n of d.notes) {
        if (n.tick >= to) break;
        if (n.tick >= from) sink?.onNote(n.pad, n.bank, n.velocity, timeOf(base + n.tick), n.length * msPerTick, n.pitch);
      }
      scheduled = upto;
    }
    if (!state.loop && unwrappedAt(now) >= len) {
      halt();
      sink?.allNotesOff?.();
    }
  }

  function start(tick: number) {
    lastLength = doc().lengthTicks;
    anchor = { time: performance.now(), tick };
    scheduled = tick;
    window.clearInterval(timer);
    timer = window.setInterval(run, TICK_MS);
    run();
  }

  function play() {
    if (state.playing) return;
    if (state.cue >= doc().lengthTicks) state.cue = 0;
    state.playing = true;
    start(state.cue);
  }

  function halt() {
    state.playing = false;
    window.clearInterval(timer);
    timer = undefined;
  }

  function stop() {
    if (!state.playing) return;
    halt();
    sink?.silence?.();
  }

  return {
    state,
    position,
    play,
    stop,
    toggle: () => (state.playing ? stop() : play()),
    seek(tick) {
      const t = Math.max(0, Math.min(Math.round(tick), doc().lengthTicks - 1));
      state.cue = t;
      if (state.playing) {
        sink?.allNotesOff?.();
        start(t);
      }
    },
    setBpm(next) {
      if (!(next > 0)) return;
      // Re-anchor, so the playhead carries on from where it is at the new speed.
      if (state.playing) {
        const now = performance.now();
        const t = unwrappedAt(now);
        state.bpm = next;
        anchor = { time: now, tick: t };
      } else {
        state.bpm = next;
      }
    },
    setLoop(loop) {
      if (state.playing && !loop) {
        // Fold the unwrapped clock back into this pass, so play ends at the end of it.
        const now = performance.now();
        const len = doc().lengthTicks;
        const t = unwrappedAt(now) % len;
        anchor = { time: now, tick: t };
        scheduled = t + (scheduled - unwrappedAt(now));
      }
      state.loop = loop;
    },
    setSink(next) {
      sink?.allNotesOff?.();
      sink = next;
    },
    dispose() {
      stop();
      sink = null;
    },
  };
}
