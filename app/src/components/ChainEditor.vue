<script setup lang="ts">
// Orders patterns into a chain and plays it: the steps laid end to end become one long
// pattern for the same play clock and outputs the pattern editor uses.
import { computed, nextTick, onBeforeUnmount, reactive, ref, watch } from "vue";
import Icon from "./Icon.vue";
import { api, type PadDetail } from "../api";
import { bpm, padLabel } from "../format";
import { MAX_STEPS, canRedo, canUndo, chainAt, chainDirty, chainOnUnit, chainSaving, chainView, editChain, revertChain, saveChain, undoChain } from "../pattern/chains";
import { createKeysSink } from "../pattern/keys";
import { createMidiSink, fanOut } from "../pattern/midi";
import { PPQ, barCount, docFromDetail, padIndex, semitones, type PatternDoc } from "../pattern/model";
import { getDraft } from "../pattern/session";
import { createTransport } from "../pattern/transport";
import { handleError, store } from "../store";

const emit = defineEmits<{ open: [slot: number] }>();

const chain = computed(() => chainAt(chainView.index));
const steps = computed(() => chain.value.steps);
const dirty = computed(() => chainDirty(chainView.index));
const missing = computed(() => steps.value.filter((s) => !store.patterns[s]));

// ---- Selecting and editing steps ----

/** The step picked, by position; new patterns go in after it. */
const picked = ref<number | null>(null);
watch(() => chainView.index, () => (picked.value = null));
watch(steps, (s) => {
  if (picked.value !== null && picked.value >= s.length) picked.value = s.length ? s.length - 1 : null;
});

/** A copy of `list` with `count` items at `at` replaced by `items`. */
function spliced(list: number[], at: number, count: number, ...items: number[]): number[] {
  const copy = [...list];
  copy.splice(at, count, ...items);
  return copy;
}

function add(slot: number) {
  if (steps.value.length >= MAX_STEPS) return;
  const at = picked.value === null ? steps.value.length : picked.value + 1;
  editChain({ steps: spliced(steps.value, at, 0, slot) });
  picked.value = at;
}

function remove() {
  if (picked.value !== null) editChain({ steps: spliced(steps.value, picked.value, 1) });
}

function move(from: number, to: number) {
  if (to < 0 || to >= steps.value.length || from === to) return;
  editChain({ steps: spliced(spliced(steps.value, from, 1), to, 0, steps.value[from]) });
  picked.value = to;
}

const dragFrom = ref<number | null>(null);
const dragOver = ref<number | null>(null);
function grab(e: PointerEvent, i: number) {
  if (e.button !== 0) return;
  picked.value = i;
  dragFrom.value = i;
  dragOver.value = i;
  (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
}
function dragTo(e: PointerEvent) {
  if (dragFrom.value === null) return;
  const cell = document.elementFromPoint(e.clientX, e.clientY)?.closest<HTMLElement>("[data-step]");
  if (cell) dragOver.value = Math.min(Number(cell.dataset.step), steps.value.length - 1);
}
function drop() {
  if (dragFrom.value !== null && dragOver.value !== null) move(dragFrom.value, dragOver.value);
  dragFrom.value = dragOver.value = null;
}
function cancelDrag() {
  dragFrom.value = dragOver.value = null;
}

// ---- The patterns, and the chain as one ----

const docs = reactive(new Map<number, PatternDoc>());
const details = reactive(new Map<number, PadDetail>());
const asked = new Set<string>();
let epoch = 0;
// What was read is only good until the unit's patterns or pads are read again.
watch(
  () => [store.patterns, store.pads, store.connected],
  () => {
    epoch++;
    asked.clear();
    docs.clear();
    details.clear();
  },
);

/** Read each thing once; gives up quietly when the unit's data was read anew meanwhile. */
async function readOnce<T>(name: string, read: () => Promise<T>, keep: (value: T) => void) {
  if (asked.has(name)) return;
  asked.add(name);
  const mine = epoch;
  try {
    const value = await read();
    if (mine === epoch) keep(value);
  } catch (e) {
    if (mine !== epoch) return;
    asked.delete(name);
    handleError(e);
  }
}

/** Unsaved edits are heard here, as in the editor. */
const docOf = (slot: number) => {
  const draft = getDraft(slot);
  return draft?.dirty && !draft.isNew ? draft.doc : docs.get(slot);
};
watch(
  () => [steps.value, store.patterns, store.connected] as const,
  async ([list]) => {
    if (!store.connected) return;
    for (const slot of new Set(list)) {
      if (!store.patterns[slot]) continue;
      await readOnce(`pattern ${slot}`, () => api.patternDetail(slot), (d) => docs.set(slot, docFromDetail(d)));
    }
  },
  { immediate: true },
);

const tempoOf = (slot: number) => {
  const s = store.status;
  const tempo = s?.usesProjectTempo ? s.projectTempo : s?.banks[Math.floor(slot / 16)]?.tempo;
  return tempo ? tempo / 100 : 120;
};

/** The clock runs at one tempo, so each pattern's ticks are stretched to its own. */
const CLOCK_BPM = 120;
const parts = computed(() => {
  let start = 0;
  return steps.value.map((slot) => {
    const doc = docOf(slot);
    const stretch = CLOCK_BPM / tempoOf(slot);
    const length = doc ? doc.lengthTicks * stretch : 0;
    const part = { slot, doc, stretch, start, length };
    start += length;
    return part;
  });
});
const whole = computed<PatternDoc>(() => {
  const notes = parts.value.flatMap(({ doc, stretch, start }) =>
    (doc?.notes ?? []).map((n) => ({ ...n, tick: start + n.tick * stretch, length: n.length * stretch })),
  );
  return {
    notes,
    lengthTicks: Math.max(1, parts.value.reduce((sum, p) => sum + p.length, 0)),
    beatsPerBar: 4,
    rows: [...new Set(notes.map(padIndex))],
  };
});
const ready = computed(() => steps.value.length > 0 && parts.value.every((p) => p.doc || !store.patterns[p.slot]));
watch(
  () => [whole.value.rows, store.pads, store.connected] as const,
  async ([rows]) => {
    if (!store.connected) return;
    for (const row of rows) {
      if (!store.pads[row]?.hasSample) continue;
      await readOnce(`pad ${row}`, () => api.padDetail(row), (d) => details.set(row, d));
    }
  },
  { immediate: true },
);

const clock = (ticks: number) => {
  const s = Math.round((ticks * 60) / (CLOCK_BPM * PPQ));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
};
const barsOf = (slot: number) => {
  const doc = docOf(slot);
  if (!doc) return "";
  const n = barCount(doc);
  return `${Number.isInteger(n) ? n : n.toFixed(2)} ${n === 1 ? "bar" : "bars"}`;
};

// ---- Playing ----

const transport = createTransport(() => whole.value, CLOCK_BPM);
watch(() => chain.value.repeat !== "Off", (loop) => transport.setLoop(loop), { immediate: true });

/** Pads with a melody play on this computer, as in the pattern editor (pattern/keys.ts). */
const melodic = computed(() => new Set(whole.value.notes.filter((n) => semitones(n.pitch)).map(padIndex)));
const playsHere = (row: number) => melodic.value.has(row) && !!details.get(row)?.sample;
const keysSink = createKeysSink(() => store.connected, playsHere, (row) => details.get(row));
transport.setSink(fanOut(createMidiSink(() => store.connected, (row) => !playsHere(row)), keysSink));
// Read samples that will play here before they are needed.
watch(
  () => [...details.keys()].filter(playsHere),
  (rows) => rows.forEach((row) => keysSink.prepare(row)),
);

// Another chain, project or connection: what plays is no longer what shows.
watch([() => chainView.index, () => store.status?.project, () => store.connected], () => {
  transport.stop();
  transport.seek(0);
});
watch(steps, (s) => !s.length && transport.stop());

const tick = ref(0);
let frame = 0;
function run() {
  tick.value = transport.position();
  frame = transport.state.playing ? requestAnimationFrame(run) : 0;
}
watch(
  () => [transport.state.playing, transport.state.cue],
  () => {
    cancelAnimationFrame(frame);
    run();
  },
);
const current = computed(() =>
  transport.state.playing ? parts.value.findIndex((p) => tick.value >= p.start && tick.value < p.start + p.length) : -1,
);
const progress = computed(() => {
  const p = parts.value[current.value];
  return p ? (tick.value - p.start) / p.length : 0;
});

function toggle() {
  if (!transport.state.playing && !ready.value) return;
  // From the top: the cue would otherwise stay where an edited chain once had a step.
  if (!transport.state.playing) transport.seek(0);
  transport.toggle();
}
async function playFrom(i: number) {
  if (!ready.value) return;
  transport.seek(Math.ceil(parts.value[i].start));
  await nextTick();
  transport.play();
}

onBeforeUnmount(() => {
  cancelAnimationFrame(frame);
  transport.dispose();
});

// ---- Saving and keys ----

const saveBlock = computed(() =>
  missing.value.length ? `Pattern ${padLabel(missing.value[0])} is empty. Remove it from the chain, or save a pattern there first.` : null,
);
const canSave = computed(() => dirty.value && !chainSaving.value && !saveBlock.value && store.connected);
/** Playback on the unit stops while it switches projects, so it stops here too. */
function save() {
  if (!canSave.value) return;
  transport.stop();
  saveChain();
}

function onKey(e: KeyboardEvent) {
  if (e.target instanceof HTMLElement && ["INPUT", "SELECT"].includes(e.target.tagName)) return;
  const mod = e.ctrlKey || e.metaKey;
  const key = e.key.toLowerCase();
  const by = key === "arrowleft" ? -1 : key === "arrowright" ? 1 : 0;
  if (key === " ") toggle();
  else if (mod && key === "z") undoChain(e.shiftKey ? 1 : -1);
  else if (mod && key === "y") undoChain(1);
  else if (mod && key === "s") save();
  else if (key === "delete" || key === "backspace") remove();
  else if (by && steps.value.length) {
    const from = picked.value ?? (by > 0 ? -1 : steps.value.length);
    if (mod && picked.value !== null) move(from, from + by);
    else picked.value = Math.min(steps.value.length - 1, Math.max(0, from + by));
  } else return;
  e.preventDefault();
}

defineExpose({ add, onKey });
</script>

<template>
  <div class="chain">
    <div class="toolbar">
      <button :class="{ playing: transport.state.playing }" :disabled="!ready && !transport.state.playing" :title="transport.state.playing ? 'Stop (Space)' : 'Play the chain (Space)'" @click="toggle">
        <Icon :name="transport.state.playing ? 'stop' : 'play'" :size="14" />
        {{ transport.state.playing ? "Stop" : "Play" }}
      </button>
      <label class="field" title="All: the chain starts over at its end. Off: it plays once. Saved with the chain.">
        <span class="label">Repeat</span>
        <select :value="chain.repeat" @change="editChain({ repeat: ($event.target as HTMLSelectElement).value })">
          <option v-for="r in [...new Set(['All', 'Off', chain.repeat])]" :key="r">{{ r }}</option>
        </select>
      </label>
      <button class="ghost icon" :disabled="!canUndo" title="Undo (Ctrl+Z)" @click="undoChain(-1)"><Icon name="undo" :size="15" /></button>
      <button class="ghost icon" :disabled="!canRedo" title="Redo (Ctrl+Shift+Z)" @click="undoChain(1)"><Icon name="redo" :size="15" /></button>
      <div class="spacer" />
      <span class="muted count">
        {{ steps.length }} of {{ MAX_STEPS }} patterns<template v-if="ready && !missing.length">, {{ clock(whole.lengthTicks) }}</template>
      </span>
      <button class="ghost" :disabled="!dirty || !chainOnUnit(chainView.index)" title="Back to the chain on the SP-404MKII" @click="revertChain">Revert</button>
      <button
        class="primary"
        :disabled="!canSave"
        :title="saveBlock ?? 'Save the chain to the SP-404MKII (Ctrl+S). The unit switches to another project and back to load it.'"
        @click="save"
      >
        {{ chainSaving ? "Saving…" : !steps.length && chainOnUnit(chainView.index) ? "Delete chain" : "Save" }}
      </button>
    </div>

    <div class="steps">
      <button
        v-for="(slot, i) in steps"
        :key="i"
        class="step"
        :data-step="i"
        :class="{ picked: picked === i, current: current === i, missing: !store.patterns[slot], dragging: dragFrom === i, over: dragOver === i && dragFrom !== i }"
        :title="store.patterns[slot] ? 'Drag to move. Double-click to open the pattern.' : 'This slot holds no pattern'"
        @pointerdown="grab($event, i)"
        @pointermove="dragTo"
        @pointerup="drop"
        @pointercancel="cancelDrag"
        @dblclick="store.patterns[slot] && emit('open', slot)"
      >
        <span class="n mono">{{ i + 1 }}</span>
        <span class="slot mono">{{ padLabel(slot) }}</span>
        <span class="muted info">{{ store.patterns[slot] ? barsOf(slot) : "Empty" }}</span>
        <span class="muted info mono">{{ bpm(Math.round(tempoOf(slot) * 100)) }}</span>
        <span v-if="current === i" class="bar" :style="{ width: `${progress * 100}%` }" />
      </button>
      <div v-for="i in MAX_STEPS - steps.length" :key="`free${i}`" class="step free" :data-step="steps.length + i - 1">
        <span class="n mono">{{ steps.length + i }}</span>
      </div>
    </div>

    <div v-if="picked !== null && steps[picked] !== undefined" class="toolbar">
      <span class="slot mono">{{ picked + 1 }}. {{ padLabel(steps[picked]) }}</span>
      <button :disabled="!ready" title="Play the chain from this pattern" @click="playFrom(picked)">Play from here</button>
      <button :disabled="picked === 0" title="Ctrl+Left" @click="move(picked, picked - 1)">Move left</button>
      <button :disabled="picked === steps.length - 1" title="Ctrl+Right" @click="move(picked, picked + 1)">Move right</button>
      <button :disabled="steps.length >= MAX_STEPS" title="Add the same pattern again, after this one" @click="add(steps[picked])">Repeat</button>
      <button :disabled="!store.patterns[steps[picked]]" title="Open the pattern in the editor" @click="emit('open', steps[picked])">Edit pattern</button>
      <button class="ghost danger" title="Delete" @click="remove">Remove</button>
    </div>

    <p class="muted hint">
      Click a pattern on the left to add it after the picked step. Drag steps to reorder them. Each pattern plays at its
      bank's tempo, or the project's. On the SP-404MKII: PATTERN SELECT, then hold HOLD and press pad {{ chainView.index + 1 }}.
    </p>
  </div>
</template>

<style scoped>
.chain {
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.toolbar {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px;
}

.field {
  display: flex;
  align-items: center;
  gap: 8px;
  margin: 0 8px;
}

.spacer {
  flex: 1;
}

.steps {
  display: grid;
  grid-template-columns: repeat(8, minmax(0, 1fr));
  gap: 8px;
}

.step {
  position: relative;
  flex-direction: column;
  align-items: flex-start;
  justify-content: flex-end;
  gap: 2px;
  height: 96px;
  padding: 8px;
  text-align: left;
  border: 1px solid var(--line-strong);
  border-radius: 8px;
  background: linear-gradient(160deg, var(--panel-2), var(--panel));
  overflow: hidden;
  touch-action: none;
  user-select: none;
}

.step.free {
  border-style: dashed;
  background: transparent;
}

.step.picked {
  border-color: var(--teal);
  background: var(--teal-soft);
}

.step.current {
  border-color: var(--accent);
}

.step.dragging {
  opacity: 0.45;
}

.step.over {
  border-color: var(--teal);
  box-shadow: 0 0 0 2px var(--teal-soft);
}

.step.missing .slot,
.step.missing .info {
  color: var(--accent);
}

.n {
  position: absolute;
  top: 7px;
  left: 9px;
  font-size: 11px;
  color: var(--faint);
}

.slot {
  font-size: 17px;
  font-weight: 600;
  color: var(--teal);
}

.info,
.count,
.hint {
  font-size: 12px;
}

.hint {
  margin: 0;
}

.bar {
  position: absolute;
  left: 0;
  bottom: 0;
  height: 3px;
  background: var(--accent);
}

button.icon {
  padding: 6px 7px;
}

button.playing {
  color: var(--accent);
  border-color: var(--accent-line);
}
</style>
