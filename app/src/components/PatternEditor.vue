<script setup lang="ts">
import { computed, onBeforeUnmount, reactive, ref, shallowRef, watch } from "vue";
import Icon from "./Icon.vue";
import PatternCanvas from "./PatternCanvas.vue";
import { BANK_LETTERS, FLAG, padLabel } from "../format";
import {
  MAX_BARS,
  MIN_BARS,
  PPQ,
  TIME_SIGNATURES,
  addNotes,
  addRow,
  barCount,
  fromPadIndex,
  padIndex,
  removeNotes,
  removeRow,
  setBeatsPerBar,
  setLength,
  ticksPerBar,
  updateNotes,
  MAX_SEMITONES,
  isLegato,
  isPoly,
  pitchOf,
  semitones,
  unifyPad,
  voiceNotes,
  voiced,
  type NoteFields,
  type PatternDoc,
  type PatternModel,
} from "../pattern/model";
import { NOTE_NAMES, SCALES, nearest, scalePitches, stepBy } from "../pattern/scale";
import { createKeysSink } from "../pattern/keys";
import { createMidiSink, fanOut } from "../pattern/midi";
import { createTransport, type NoteSink } from "../pattern/transport";
import { clipboard, savePattern, saving } from "../pattern/session";
import { editBlock, handleError, setPadParam, store } from "../store";
import { api, type PadDetail } from "../api";
import { playMs } from "../playRate";

const props = defineProps<{ model: PatternModel }>();

/** Step-grid resolutions, in ticks; the same value is the roll's snap. */
const GRIDS = [
  { ticks: 240, label: "1/8" },
  { ticks: 160, label: "1/8T" },
  { ticks: 120, label: "1/16" },
  { ticks: 80, label: "1/16T" },
  { ticks: 60, label: "1/32" },
];

/** Editor settings, kept while the app runs so every pattern opens the same way. */
const view = editorView;

const doc = computed(() => props.model.doc);
const selection = shallowRef<Set<number>>(new Set());
const canvas = ref<InstanceType<typeof PatternCanvas> | null>(null);
const root = ref<HTMLDivElement | null>(null);

// Ids of deleted notes leave the selection, so counts and copies stay right.
watch(doc, (d) => {
  const s = selection.value;
  if (!s.size) return;
  const live = new Set(d.notes.map((n) => n.id));
  const kept = new Set([...s].filter((id) => live.has(id)));
  if (kept.size !== s.size) selection.value = kept;
});

/** In the keys, a pad's plain notes become chromatic along with the rest: the unit plays
 * the two kinds as separate voices. Every edit also marks chromatic notes as Poly or not,
 * after their pad: the unit goes by the note. */
function commit(next: PatternDoc) {
  if (view.mode === "keys" && active.value !== null) next = unifyPad(next, active.value);
  next = voiceNotes(next, polyPad);
  if (next !== doc.value) props.model.commit(next);
}
function polyPad(row: number): boolean | undefined {
  const d = details.get(row);
  return d && isPoly(d);
}
const select = (ids: Set<number>) => (selection.value = ids);

// ---- Transport ----

const transport = createTransport(() => props.model.doc, props.model.bankTempo > 0 ? props.model.bankTempo / 100 : 120);
const tempoText = ref(transport.state.bpm.toFixed(1));

/** Rows sounding right now, with a count each, since notes on one pad overlap. */
const sounding = reactive(new Map<number, number>());
const litKey = (row: number, semis: number) => row * 100 + semis + MAX_SEMITONES;
const lit = computed(() => {
  const set = new Set<number>();
  for (const k of sounding.keys()) {
    const row = Math.floor(k / 100);
    if (view.mode !== "keys") set.add(row);
    else if (row === active.value) set.add((k % 100) - MAX_SEMITONES);
  }
  return set;
});
let timers: number[] = [];

/** Lights the row of each note as it plays. */
const lightSink: NoteSink = {
  onNote(pad, bank, _velocity, at, lengthMs, pitch) {
    const row = litKey(bank * 16 + pad, semitones(pitch));
    const on = window.setTimeout(() => {
      sounding.set(row, (sounding.get(row) ?? 0) + 1);
      const off = window.setTimeout(() => {
        const left = (sounding.get(row) ?? 1) - 1;
        if (left > 0) sounding.set(row, left);
        else sounding.delete(row);
      }, Math.min(400, Math.max(60, lengthMs)));
      timers.push(off);
    }, Math.max(0, at - performance.now()));
    timers.push(on);
    if (timers.length > 512) timers = timers.slice(-256);
  },
  allNotesOff() {
    timers.forEach((t) => window.clearTimeout(t));
    timers = [];
    sounding.clear();
  },
};
/** Pads with a melody, and the one open in the keys, play here: the unit cannot play a pad
 * at another pitch live. All of a pad's notes play in one place, so they cut each other. */
const melodic = computed(() => new Set(doc.value.notes.filter((n) => semitones(n.pitch)).map(padIndex)));
const playsHere = (row: number) =>
  (melodic.value.has(row) || (view.mode === "keys" && active.value === row)) && !!details.get(row)?.sample;
const midiSink = createMidiSink(
  () => view.sound && store.connected,
  (row) => !playsHere(row),
);
const keysSink = createKeysSink(() => view.sound && store.connected, playsHere, (row) => details.get(row));
const sink = fanOut(lightSink, midiSink, keysSink);
transport.setSink(sink);

function audition(row: number) {
  const { pad, bank } = fromPadIndex(row);
  sink.onNote(pad, bank, view.velocity, performance.now(), 150, 0);
}

/** Hear a key of the pad open in the keys. */
async function auditionKey(semis: number) {
  const row = active.value;
  if (row === null || !view.sound || !details.get(row)?.sample || !(await keysSink.prepare(row))) return;
  const { pad, bank } = fromPadIndex(row);
  sink.onNote(pad, bank, view.velocity, performance.now(), 300, voiced(pitchOf(semis), !!polyPad(row)));
}

function toggleSound() {
  view.sound = !view.sound;
  if (!view.sound) {
    midiSink.silence?.();
    keysSink.silence?.();
  }
}

function setTempo() {
  const v = Number(tempoText.value.replace(",", "."));
  if (Number.isFinite(v) && v >= 20 && v <= 300) transport.setBpm(Math.round(v * 10) / 10);
  tempoText.value = transport.state.bpm.toFixed(1);
}

// Stop puts the playhead back where play started; bring that into view when zoomed in.
watch(
  () => transport.state.playing,
  (playing) => !playing && canvas.value?.reveal(transport.state.cue),
);

/** The playhead as bar.beat.tick, updated every frame while playing. */
const shownTick = ref(0);
let clockFrame = 0;
function runClock() {
  shownTick.value = transport.position();
  clockFrame = transport.state.playing ? requestAnimationFrame(runClock) : 0;
}
watch(
  () => [transport.state.playing, transport.state.cue],
  () => {
    cancelAnimationFrame(clockFrame);
    runClock();
  },
  { immediate: true },
);
const positionText = computed(() => {
  const t = Math.floor(shownTick.value);
  const tpb = ticksPerBar(doc.value);
  const bar = Math.floor(t / tpb) + 1;
  const beat = Math.floor((t % tpb) / PPQ) + 1;
  const tick = t % PPQ;
  return `${bar}.${beat}.${String(tick).padStart(3, "0")}`;
});

onBeforeUnmount(() => {
  cancelAnimationFrame(clockFrame);
  transport.dispose();
  lightSink.allNotesOff?.();
});

function seek(tick: number) {
  transport.seek(tick);
}

// ---- Length and time signature ----

const bars = computed(() => barCount(doc.value));
const barOptions = computed(() => {
  const list: number[] = Array.from({ length: MAX_BARS - MIN_BARS + 1 }, (_, i) => MIN_BARS + i);
  if (!Number.isInteger(bars.value)) list.push(bars.value);
  return list.sort((a, b) => a - b);
});
const barText = (b: number) => (Number.isInteger(b) ? String(b) : b.toFixed(2));

function setBars(value: string) {
  commit(setLength(doc.value, Number(value) * ticksPerBar(doc.value)));
}

function setTime(value: string) {
  commit(setBeatsPerBar(doc.value, Number(value)));
}

// ---- Rows ----

const freePads = computed(() => {
  const used = new Set(doc.value.rows);
  return BANK_LETTERS.map((letter, bank) => ({
    letter,
    pads: Array.from({ length: 16 }, (_, i) => bank * 16 + i).filter((p) => !used.has(p)),
  })).filter((g) => g.pads.length);
});
const padOption = (p: number) => {
  const name = store.pads[p]?.name;
  return name ? `${padLabel(p)}  ${name}` : padLabel(p);
};
const addPad = ref("");
watch(addPad, (v) => {
  if (v === "") return;
  commit(addRow(doc.value, Number(v)));
  picked.value = Number(v);
  addPad.value = "";
});

// ---- The picked pad, and how long pads ring ----

/** Details of the pads with a row, read from the unit when the row first shows, and again
 * whenever the pad list is (a refresh, another project). */
const details = reactive(new Map<number, PadDetail>());
const asked = new Set<number>();
let padsRead: unknown = null;
watch(
  () => [doc.value.rows, store.pads, store.connected] as const,
  async ([rows, pads, connected]) => {
    if (pads !== padsRead || !connected) {
      padsRead = pads;
      asked.clear();
      details.clear();
    }
    if (!connected) return;
    for (const row of rows) {
      if (asked.has(row) || !pads[row]?.hasSample) continue;
      asked.add(row);
      try {
        const detail = await api.padDetail(row);
        if (padsRead !== pads) return;
        details.set(row, detail);
      } catch (e) {
        asked.delete(row);
        return handleError(e);
      }
    }
  },
  { immediate: true },
);

const gateOf = (row: number) => details.get(row)?.params.find((p) => p.name === "gate")?.value;

const picked = ref<number | null>(null);
// The keys show one pad's notes, so a selection made elsewhere would move notes unseen.
watch([() => view.mode, picked], () => view.mode === "keys" && select(new Set()));
/** The row last clicked, or the first one. */
const active = computed(() => {
  const rows = doc.value.rows;
  return picked.value !== null && rows.includes(picked.value) ? picked.value : (rows[0] ?? null);
});
// Read samples that will play here before they are needed.
watch(
  () => [...details.keys()].filter(playsHere),
  (rows) => rows.forEach((row) => keysSink.prepare(row)),
);

const gateBlock = computed(() => {
  if (active.value === null) return "Add a pad first";
  if (!store.pads[active.value]?.hasSample) return "This pad holds no sample";
  return editBlock(active.value) ?? (gateOf(active.value) === undefined ? "Reading the pad…" : null);
});

const scale = computed(() => scalePitches(view.scale, view.scaleRoot));
const padNotes = computed(() => doc.value.notes.filter((n) => padIndex(n) === active.value));
const offScale = computed(() => padNotes.value.filter((n) => !scale.value.includes(semitones(n.pitch))));

/** Move notes outside the scale onto it: the selected ones, or all of the pad's. */
function fitToScale() {
  const some = offScale.value.filter((n) => selection.value.has(n.id));
  const fitted = some.length ? some : offScale.value;
  const changes = new Map(fitted.map((n) => [n.id, { pitch: pitchOf(nearest(scale.value, semitones(n.pitch))) }]));
  const next = updateNotes(doc.value, changes);
  // Two notes that started together may have landed on one pitch.
  const taken = new Set(next.notes.filter((n) => padIndex(n) === active.value && !changes.has(n.id)).map((n) => `${n.tick}:${semitones(n.pitch)}`));
  const doubles = new Set<number>();
  for (const n of next.notes) {
    if (!changes.has(n.id)) continue;
    const at = `${n.tick}:${semitones(n.pitch)}`;
    if (taken.has(at)) doubles.add(n.id);
    taken.add(at);
  }
  commit(doubles.size ? removeNotes(next, doubles) : next);
}

/** Notes of the pad that don't match its Voices setting, such as from before it changed. */
const misvoiced = computed(() => {
  const poly = active.value === null ? undefined : polyPad(active.value);
  return poly === undefined ? 0 : padNotes.value.filter((n) => voiced(n.pitch, poly) !== n.pitch).length;
});

const flagsOf = (row: number) => details.get(row)?.params.find((p) => p.name === "mode-flags")?.value ?? 0;

/** Mono, Legato or Poly: the pad's Chromatic setting. */
async function setVoices(e: Event) {
  const input = e.target as HTMLSelectElement;
  root.value?.focus({ preventScroll: true });
  const row = active.value;
  if (row === null) return;
  const both = FLAG.legato | FLAG.poly;
  const detail = await setPadParam(row, "mode-flags", (flagsOf(row) & ~both) | Number(input.value));
  if (detail) {
    details.set(row, detail);
    commit(doc.value);
  } else input.value = String(flagsOf(row) & both);
}

async function setGate(e: Event) {
  const input = e.target as HTMLInputElement;
  // Space should play again, not flip the switch.
  root.value?.focus({ preventScroll: true });
  const row = active.value;
  if (row === null) return;
  const detail = await setPadParam(row, "gate", input.checked ? 1 : 0);
  if (detail) details.set(row, detail);
  else input.checked = gateOf(row) === 1;
}

/** Ticks each Gate-off pad sounds for at the tempo here; Gate-on pads follow their notes. */
const ring = computed(() => {
  const ticksPerMs = (transport.state.bpm * PPQ) / 60_000;
  const map = new Map<number, { ticks: number; legato: boolean }>();
  for (const [row, d] of details) {
    if (d.sample && gateOf(row) === 0) map.set(row, { ticks: playMs(d) * ticksPerMs, legato: isLegato(d) });
  }
  return map;
});
const ringText = computed(() => {
  const d = active.value === null ? undefined : details.get(active.value);
  if (!d?.sample || gateOf(d.index) !== 0) return "";
  const ms = playMs(d);
  return Number.isFinite(ms) ? `rings ${(ms / 1000).toFixed(1)} s` : "loops";
});

// ---- Full window ----

const expanded = ref(false);
function toggleExpanded() {
  expanded.value = !expanded.value;
  root.value?.focus({ preventScroll: true });
}

// ---- Editing selection ----

const selectedNotes = () => doc.value.notes.filter((n) => selection.value.has(n.id));

function deleteSelected() {
  if (selection.value.size) commit(removeNotes(doc.value, selection.value));
}

function copy() {
  const notes = selectedNotes();
  if (!notes.length) return;
  const start = Math.floor(Math.min(...notes.map((n) => n.tick)) / view.grid) * view.grid;
  const end = Math.max(...notes.map((n) => n.tick + n.length));
  clipboard.notes = notes.map(({ id: _, ...n }) => ({ ...n, tick: n.tick - start }));
  // A whole number of grid steps, so pasting again and again stays on the grid.
  clipboard.span = Math.max(view.grid, Math.ceil((end - start) / view.grid) * view.grid);
}

/** Paste at the cue (the playhead when stopped); the cue moves past what was pasted. */
function paste(at = transport.state.cue) {
  if (!clipboard.notes.length) return;
  const fields: NoteFields[] = clipboard.notes.map((n) => ({ ...n, tick: n.tick + at }));
  const { doc: next, ids } = addNotes(doc.value, fields);
  commit(next);
  select(new Set(ids));
  if (!transport.state.playing) transport.seek(Math.min(at + clipboard.span, doc.value.lengthTicks - 1));
  canvas.value?.reveal(at);
}

/** Copies of the selection, straight after it. */
function duplicate() {
  const notes = selectedNotes();
  if (!notes.length) return;
  copy();
  const start = Math.floor(Math.min(...notes.map((n) => n.tick)) / view.grid) * view.grid;
  paste(start + clipboard.span);
}

/** Move the selection by `ticks` and `rowsBy` rows, if it all fits. */
function nudge(ticks: number, rowsBy: number) {
  const notes = selectedNotes();
  if (!notes.length) return;
  const rows = doc.value.rows;
  const changes = new Map<number, Partial<NoteFields>>();
  for (const n of notes) {
    const tick = n.tick + ticks;
    if (view.mode === "keys") {
      const from = semitones(n.pitch);
      // A whole octave moves as it is; a single step goes to the scale's next note.
      const semis = Math.abs(rowsBy) === 12 ? from - rowsBy : stepBy(scale.value, from, -rowsBy);
      if (tick < 0 || tick >= doc.value.lengthTicks || semis === undefined || Math.abs(semis) > MAX_SEMITONES) return;
      changes.set(n.id, rowsBy ? { tick, pitch: pitchOf(semis) } : { tick });
      continue;
    }
    const r = rows.indexOf(padIndex(n)) + rowsBy;
    if (tick < 0 || tick >= doc.value.lengthTicks || r < 0 || r >= rows.length) return;
    changes.set(n.id, { tick, ...fromPadIndex(rows[r]) });
  }
  commit(updateNotes(doc.value, changes));
}

const isField = (t: EventTarget | null) => t instanceof HTMLElement && ["INPUT", "SELECT", "TEXTAREA"].includes(t.tagName);

/** Keys reach the editor after a click anywhere in it except a field. */
function takeFocus(e: PointerEvent) {
  if (!isField(e.target)) root.value?.focus({ preventScroll: true });
}

function onKey(e: KeyboardEvent) {
  if (isField(e.target)) return;
  const mod = e.ctrlKey || e.metaKey;
  const key = e.key.toLowerCase();
  let handled = true;
  if (key === " ") transport.toggle();
  else if (mod && key === "z" && !e.shiftKey) props.model.undo();
  else if (mod && (key === "y" || (key === "z" && e.shiftKey))) props.model.redo();
  else if (mod && key === "a") select(new Set(doc.value.notes.filter((n) => view.mode !== "keys" || padIndex(n) === active.value).map((n) => n.id)));
  else if (mod && key === "c") copy();
  else if (mod && key === "x") {
    copy();
    deleteSelected();
  } else if (mod && key === "v") paste();
  else if (mod && key === "d") duplicate();
  else if (mod && key === "s") {
    if (props.model.dirty) save();
  }
  else if (key === "delete" || key === "backspace") deleteSelected();
  else if (key === "escape") {
    if (selection.value.size || !expanded.value) select(new Set());
    else toggleExpanded();
  } else if (key === "f" && !mod) toggleExpanded();
  else if (key === "home") transport.seek(0);
  else if (key === "arrowleft" || key === "arrowright") {
    const step = (e.shiftKey ? ticksPerBar(doc.value) : view.grid) * (key === "arrowleft" ? -1 : 1);
    if (selection.value.size) nudge(step, 0);
    else {
      transport.seek(Math.max(0, transport.state.cue + step));
      canvas.value?.reveal(transport.state.cue);
    }
  } else if ((key === "arrowup" || key === "arrowdown") && selection.value.size) nudge(0, (key === "arrowup" ? -1 : 1) * (view.mode === "keys" && e.shiftKey ? 12 : 1));
  else handled = false;
  if (handled) e.preventDefault();
}

async function save() {
  await savePattern(props.model);
}

const noteCount = computed(() => doc.value.notes.length);
</script>

<script lang="ts">
/** Shared by every editor instance, and kept while the app runs. */
const editorView = reactive({
  mode: "grid" as "grid" | "roll" | "keys",
  grid: 120,
  snap: true,
  velocity: 127,
  /** Play the notes on the SP-404MKII over USB MIDI while the playhead runs. */
  sound: true,
  /** The piano roll's scale, by id, and its root as semitones above C. */
  scale: "chromatic",
  scaleRoot: 0,
});
</script>

<template>
  <div ref="root" class="editor" :class="{ expanded }" tabindex="0" @keydown="onKey" @pointerdown="takeFocus">
    <div class="toolbar">
      <span v-if="expanded" class="slot mono">{{ padLabel(model.slot) }}</span>
      <div class="segmented">
        <button :class="{ on: view.mode === 'grid' }" title="Click steps on and off" @click="view.mode = 'grid'">Step grid</button>
        <button :class="{ on: view.mode === 'roll' }" title="Move, stretch and select notes" @click="view.mode = 'roll'">Pads</button>
        <button :class="{ on: view.mode === 'keys' }" title="One pad as a piano roll: its notes by pitch" @click="view.mode = 'keys'">Piano roll</button>
      </div>

      <label class="field">
        <span class="label">{{ view.mode === "grid" ? "Steps" : "Grid" }}</span>
        <select v-model.number="view.grid">
          <option v-for="g in GRIDS" :key="g.ticks" :value="g.ticks">{{ g.label }}</option>
        </select>
      </label>

      <label v-if="view.mode !== 'grid'" class="field" title="Hold Alt while dragging to place freely">
        <span class="label">Snap</span>
        <span class="switch"><input v-model="view.snap" type="checkbox" /><span /></span>
      </label>

      <label class="field" title="Velocity of notes you add (1–127)">
        <span class="label">Velocity</span>
        <input
          class="num mono"
          :value="view.velocity"
          @change="view.velocity = Math.min(127, Math.max(1, Math.round(Number(($event.target as HTMLInputElement).value)) || view.velocity)); ($event.target as HTMLInputElement).value = String(view.velocity)"
          @keydown.enter="($event.target as HTMLInputElement).blur()"
        />
      </label>

      <div class="group">
        <button class="ghost icon" title="Zoom out (Ctrl + wheel)" @click="canvas?.zoomBy(1 / 1.5)"><Icon name="minus" :size="14" /></button>
        <button class="ghost icon" title="Zoom in (Ctrl + wheel)" @click="canvas?.zoomBy(1.5)"><Icon name="plus" :size="14" /></button>
        <button class="ghost" :disabled="!canvas?.zoomed" title="Show the whole pattern" @click="canvas?.fit()">Fit</button>
      </div>

      <div class="group">
        <button class="ghost icon" :disabled="!model.canUndo" title="Undo (Ctrl+Z)" @click="model.undo()"><Icon name="undo" :size="15" /></button>
        <button class="ghost icon" :disabled="!model.canRedo" title="Redo (Ctrl+Shift+Z)" @click="model.redo()"><Icon name="redo" :size="15" /></button>
      </div>

      <div class="spacer" />

      <button :title="expanded ? 'Back to the normal size (F or Esc)' : 'Fill the window (F)'" @click="toggleExpanded">
        <Icon :name="expanded ? 'collapse' : 'expand'" :size="14" />
        {{ expanded ? "Shrink" : "Expand" }}
      </button>
      <button class="ghost" :disabled="!model.dirty || model.isNew" title="Back to the pattern as last read or saved" @click="model.revert()">Revert</button>
      <button
        class="primary"
        :disabled="!model.dirty || saving"
        title="Save the pattern to the SP-404MKII (Ctrl+S). The unit switches to another project and back to load it."
        @click="save"
      >
        {{ saving ? "Saving…" : "Save" }}
      </button>
    </div>

    <div class="toolbar">
      <div class="group">
        <button :class="{ playing: transport.state.playing }" :title="transport.state.playing ? 'Stop (Space)' : 'Play (Space)'" @click="transport.toggle()">
          <Icon :name="transport.state.playing ? 'stop' : 'play'" :size="14" />
          {{ transport.state.playing ? "Stop" : "Play" }}
        </button>
        <button class="icon" :class="{ on: transport.state.loop }" title="Loop" @click="transport.setLoop(!transport.state.loop)">
          <Icon name="loop" :size="15" />
        </button>
        <button
          class="icon"
          :class="{ on: view.sound }"
          :title="view.sound ? 'Playing the pads on the SP-404MKII over USB MIDI (click to mute)' : 'Muted: the playhead runs silently (click to play the pads on the SP-404MKII)'"
          @click="toggleSound"
        >
          <Icon name="headphones" :size="15" />
        </button>
        <span class="position mono" title="Bar . beat . tick">{{ positionText }}</span>
      </div>

      <label class="field" title="Tempo for the playhead here; the bank tempo on the unit is unchanged">
        <span class="label">Tempo</span>
        <input v-model="tempoText" class="num mono" @change="setTempo" @keydown.enter="($event.target as HTMLInputElement).blur()" />
      </label>

      <label class="field">
        <span class="label">Bars</span>
        <select :value="bars" @change="setBars(($event.target as HTMLSelectElement).value)">
          <option v-for="b in barOptions" :key="b" :value="b">{{ barText(b) }}</option>
        </select>
      </label>

      <label class="field">
        <span class="label">Time</span>
        <select :value="doc.beatsPerBar" @change="setTime(($event.target as HTMLSelectElement).value)">
          <option v-for="t in TIME_SIGNATURES" :key="t" :value="t">{{ t }}/4</option>
        </select>
      </label>

      <label class="field">
        <span class="label">Add pad</span>
        <select v-model="addPad" :disabled="!freePads.length">
          <option value="">Choose…</option>
          <optgroup v-for="g in freePads" :key="g.letter" :label="`Bank ${g.letter}`">
            <option v-for="p in g.pads" :key="p" :value="String(p)">{{ padOption(p) }}</option>
          </optgroup>
        </select>
      </label>

      <label v-if="view.mode === 'keys' && active !== null" class="field" title="The pad whose notes are shown">
        <span class="label">Pad</span>
        <select :value="active" @change="picked = Number(($event.target as HTMLSelectElement).value)">
          <option v-for="p in doc.rows" :key="p" :value="p">{{ padOption(p) }}</option>
        </select>
      </label>

      <template v-if="view.mode === 'keys' && active !== null">
        <label class="field" title="Notes you add or move keep to this scale. The sample's own pitch counts as C.">
          <span class="label">Scale</span>
          <select v-if="view.scale !== 'chromatic'" v-model.number="view.scaleRoot" aria-label="Root note">
            <option v-for="(name, i) in NOTE_NAMES" :key="name" :value="i">{{ name }}</option>
          </select>
          <select v-model="view.scale" aria-label="Scale">
            <option v-for="s in SCALES" :key="s.id" :value="s.id">{{ s.name }}</option>
          </select>
        </label>
        <button v-if="offScale.length" title="Move the notes outside the scale to its nearest notes: the selected ones, or all of this pad's" @click="fitToScale">
          Fit {{ offScale.length }} to scale
        </button>
        <label
          class="field"
          :title="gateBlock ?? `How ${padLabel(active)}'s notes share the pad. Mono: each starts the sample again and cuts off the last. Legato: a note that comes while the pad still sounds only changes the pitch, and the sample plays on. Poly: they sound together. Changes the pad on the SP-404MKII, and this pattern's notes when you save it; other patterns keep theirs until edited.`"
        >
          <span class="label">Voices</span>
          <select :value="flagsOf(active) & (FLAG.legato | FLAG.poly)" :disabled="!!gateBlock" @change="setVoices">
            <option :value="0">Mono</option>
            <option :value="FLAG.legato">Legato</option>
            <option :value="FLAG.poly">Poly</option>
          </select>
        </label>
        <button
          v-if="misvoiced"
          title="These notes were saved with another Voices setting, and the SP-404MKII plays them that way. Change them to match the pad, then save."
          @click="commit(doc)"
        >
          Update {{ misvoiced }} {{ misvoiced === 1 ? "note" : "notes" }} to {{ active !== null && polyPad(active) ? "Poly" : "one voice" }}
        </button>
      </template>

      <label
        v-if="active !== null"
        class="field"
        :title="gateBlock ?? `Gate on: ${padLabel(active)} stops when its note ends. Off: the sample plays out. Changes the pad on the SP-404MKII, for every pattern. Click a row to pick its pad.`"
      >
        <span class="label">Gate</span>
        <span v-if="view.mode !== 'keys'" class="mono picked">{{ padLabel(active) }}</span>
        <span class="switch">
          <input type="checkbox" :checked="gateOf(active) === 1" :disabled="!!gateBlock" @change="setGate" /><span />
        </span>
        <span class="muted count">{{ ringText }}</span>
      </label>

      <div class="spacer" />
      <span class="muted count">
        {{ noteCount }} {{ noteCount === 1 ? "note" : "notes" }}<template v-if="selection.size">, {{ selection.size }} selected</template>
      </span>
    </div>

    <PatternCanvas
      ref="canvas"
      :doc="doc"
      :mode="view.mode"
      :grid="view.grid"
      :snap="view.snap"
      :selection="selection"
      :velocity="view.velocity"
      :playing="transport.state.playing"
      :cue="transport.state.cue"
      :position="transport.position"
      :lit="lit"
      :active="active"
      :ring="ring"
      :fill="expanded"
      :scale="scale"
      @activate="picked = $event"
      @key="auditionKey"
      @commit="commit"
      @select="select"
      @seek="seek"
      @audition="audition"
      @remove-row="(row) => commit(removeRow(doc, row))"
    />

    <p v-if="!doc.rows.length" class="muted hint">No pads yet. Choose one under Add pad to start a row.</p>
    <p v-else class="muted hint">
      <template v-if="view.mode === 'grid'">Click or drag across steps to turn them on and off.</template>
      <template v-else>
        Click to add a note; drag to move, drag its end to stretch, Ctrl-drag to copy. Drag on empty space to
        select. Right-click or Delete removes.
        <template v-if="view.mode === 'keys'">
          Up and Down move the selection to the next note of the scale, with Shift an octave. The SP-404MKII reaches an octave either
          way. In this editor, pitched pads play through this computer, without the unit's effects; a saved pattern plays them on the unit.
        </template>
        A faint tail shows how long a Gate-off pad rings.
      </template>
      Drag the velocity bars up and down. Click the ruler to move the playhead.
    </p>
  </div>
</template>

<style scoped>
.editor {
  display: flex;
  flex-direction: column;
  gap: 10px;
  outline: none;
}

.editor.expanded {
  position: fixed;
  inset: 0;
  z-index: 5;
  padding: 14px;
  background: var(--panel);
}

.slot {
  font-size: 18px;
  font-weight: 600;
  color: var(--teal);
}

.picked {
  color: var(--teal);
}

.toolbar {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px 16px;
}

.group {
  display: flex;
  align-items: center;
  gap: 4px;
}

.spacer {
  flex: 1;
}

.field {
  display: flex;
  align-items: center;
  gap: 8px;
}

.segmented {
  display: inline-flex;
  border: 1px solid var(--line-strong);
  border-radius: 6px;
  overflow: hidden;
}

.segmented button {
  border: none;
  border-radius: 0;
  background: transparent;
  color: var(--muted);
}

.segmented button + button {
  border-left: 1px solid var(--line-strong);
}

.segmented button.on {
  background: var(--teal-soft);
  color: var(--teal);
}

button.icon {
  padding: 6px 7px;
}

button.on:not(.segmented button) {
  color: var(--teal);
  border-color: rgba(69, 212, 184, 0.45);
  background: var(--teal-soft);
}

button.playing {
  color: var(--accent);
  border-color: var(--accent-line);
}

.num {
  width: 58px;
  text-align: right;
}

.position {
  min-width: 86px;
  padding-left: 8px;
  color: var(--text);
}

.count {
  font-size: 12px;
}

.hint {
  margin: 0;
  font-size: 12px;
}
</style>
