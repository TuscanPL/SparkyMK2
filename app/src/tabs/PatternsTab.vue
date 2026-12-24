<script setup lang="ts">
import { computed, ref, shallowRef, watch } from "vue";
import ChainEditor from "../components/ChainEditor.vue";
import BankStrip from "../components/BankStrip.vue";
import PadGrid from "../components/PadGrid.vue";
import PatternEditor from "../components/PatternEditor.vue";
import { api, type PatternDetail } from "../api";
import { bpm, padLabel } from "../format";
import { exportPattern } from "../exporting";
import { handleError, loadPatterns, store } from "../store";
import { barCount, createModel, docFromDetail, emptyDoc, type PatternModel } from "../pattern/model";
import { CHAINS, chainAt, chainDirty, chainView, chainsLoading, forgetChains, loadChains } from "../pattern/chains";
import { dropDraft, getDraft, setDraft } from "../pattern/session";

const counts = computed(() => {
  const c = new Array(10).fill(0);
  store.patterns.forEach((exists, i) => exists && c[Math.floor(i / 16)]++);
  return c;
});

const detail = ref<PatternDetail | null>(null);
/** The pattern being edited: the slot's draft, or a fresh copy of what the unit holds. */
const model = shallowRef<PatternModel | null>(null);
/** Bumped when a draft is made or dropped, so the slot names follow. */
const drafts = ref(0);
/** The unit is rendering a Bounce or MULTIPAD export, in real time. */
const rendering = ref(false);
const loading = ref(false);
let request = 0;

if (!store.patterns.length && !store.patternsLoading) loadPatterns();

const bars = computed(() => {
  const m = model.value;
  if (!m) return "";
  const value = barCount(m.doc);
  return Number.isInteger(value) ? String(value) : value.toFixed(2);
});

/** What a slot shows in the grid: the unit's pattern, edits not saved, or a new one. */
function slotText(index: number): string {
  void drafts.value;
  const draft = getDraft(index);
  if (draft?.isNew) return "New";
  if (store.patterns[index]) return draft?.dirty ? "Edited" : "Pattern";
  return "";
}

watch(
  () => [store.selectedPattern, store.patterns] as const,
  async ([slot]) => {
    const token = ++request;
    detail.value = null;
    model.value = slot === null ? null : (getDraft(slot) ?? null);
    if (slot === null || !store.patterns[slot]) return;
    loading.value = !model.value;
    try {
      const d = await api.patternDetail(slot);
      if (token !== request) return;
      detail.value = d;
      if (!model.value) {
        const m = createModel(slot, docFromDetail(d), { bankTempo: d.bankTempo, isNew: false });
        setDraft(m);
        drafts.value++;
        model.value = m;
      }
    } catch (e) {
      if (token === request) handleError(e);
    } finally {
      if (token === request) loading.value = false;
    }
  },
  { immediate: true },
);

// ---- Chains ----

const chainEditor = ref<InstanceType<typeof ChainEditor> | null>(null);

// Read along with the patterns, so a refresh or another project brings both up to date.
watch(
  () => [chainView.open, store.patterns, store.connected] as const,
  ([open, patterns, connected]) => {
    if (!connected || !patterns.length) forgetChains();
    else if (open) loadChains();
  },
  { immediate: true },
);

function pickSlot(index: number) {
  if (!chainView.open) store.selectedPattern = index;
  else if (store.patterns[index]) chainEditor.value?.add(index);
}

function openPattern(slot: number) {
  chainView.open = false;
  store.bank = Math.floor(slot / 16);
  store.selectedPattern = slot;
}

/** Times the open chain plays the pattern in a slot. */
const uses = (index: number) => chainAt(chainView.index).steps.filter((s) => s === index).length;

const chainTitle = (i: number) => {
  const n = chainAt(i).steps.length;
  return `Chain ${i + 1}: ${n ? `${n} ${n === 1 ? "pattern" : "patterns"}` : "empty"}${chainDirty(i) ? ", not saved" : ""}`;
};

function chainKeys(e: KeyboardEvent) {
  if (chainView.open) chainEditor.value?.onKey(e);
}

/**
 * Start an empty pattern in an empty slot, with a row for each pad of the slot's bank
 * that holds a sample; rows can be added and removed after.
 */
function newPattern(slot: number) {
  const bank = Math.floor(slot / 16);
  const rows = store.pads.filter((p) => p.hasSample && Math.floor(p.index / 16) === bank).map((p) => p.index);
  const m = createModel(slot, emptyDoc(rows), { bankTempo: store.status?.banks[bank]?.tempo ?? 0, isNew: true });
  setDraft(m);
  drafts.value++;
  model.value = m;
}

function discardNew(slot: number) {
  dropDraft(slot);
  drafts.value++;
  model.value = null;
}
</script>

<template>
  <div class="patterns">
    <BankStrip :counts="counts" :loading="store.patternsLoading" />

    <div class="body">
      <section class="left" tabindex="-1" @keydown="chainKeys">
        <div class="segmented">
          <button :class="{ on: !chainView.open }" title="Edit single patterns" @click="chainView.open = false">Patterns</button>
          <button :class="{ on: chainView.open }" title="Put patterns in order and play them one after another" @click="chainView.open = true">Chains</button>
        </div>
        <PadGrid
          :bank="store.bank"
          :selected="chainView.open ? null : store.selectedPattern"
          :filled="(i) => !!store.patterns[i] || !!slotText(i)"
          accent="teal"
          @select="pickSlot"
        >
          <template #default="{ index }">
            <span v-if="slotText(index)" class="slot-name" :class="{ draft: slotText(index) !== 'Pattern' }">
              {{ slotText(index) }}
            </span>
            <span v-if="chainView.open && uses(index)" class="uses mono">×{{ uses(index) }}</span>
          </template>
        </PadGrid>
      </section>

      <section v-if="chainView.open" class="detail panel" tabindex="-1" @keydown="chainKeys">
        <div class="chains">
          <button
            v-for="(_, i) in CHAINS"
            :key="i"
            class="mono"
            :class="{ on: chainView.index === i, filled: chainAt(i).steps.length }"
            :title="chainTitle(i)"
            @click="chainView.index = i"
          >
            {{ i + 1 }}<span v-if="chainDirty(i)" class="dot" />
          </button>
          <span v-if="chainsLoading" class="spinner" />
        </div>
        <ChainEditor ref="chainEditor" @open="openPattern" />
      </section>

      <section v-else class="detail panel">
        <div v-if="store.selectedPattern === null" class="placeholder muted">Select a pattern slot.</div>
        <div v-else-if="!store.patterns[store.selectedPattern] && !model" class="placeholder muted empty">
          {{ padLabel(store.selectedPattern) }} holds no pattern.
          <button class="primary" @click="newPattern(store.selectedPattern)">New pattern</button>
        </div>
        <div v-else-if="loading" class="placeholder muted"><span class="spinner" /> Reading pattern…</div>

        <template v-else-if="model">
          <header class="head">
            <span class="slot-label mono">{{ padLabel(model.slot) }}</span>
            <div class="facts">
              <div><span class="label">Length</span><span class="mono">{{ bars }} {{ bars === "1" ? "bar" : "bars" }}</span></div>
              <div><span class="label">Time</span><span class="mono">{{ model.doc.beatsPerBar }}/4</span></div>
              <div><span class="label">Bank tempo</span><span class="mono">{{ model.bankTempo ? bpm(model.bankTempo) : "?" }}</span></div>
              <div><span class="label">Notes</span><span class="mono">{{ model.doc.notes.length }}</span></div>
              <div v-if="detail?.controlEvents"><span class="label">Controls</span><span class="mono">{{ detail.controlEvents }}</span></div>
            </div>
            <span v-if="model.isNew" class="state">New, not on the unit</span>
            <span v-else-if="model.dirty" class="state">Edited, not saved</span>
            <div class="spacer" />
            <button v-if="model.isNew" class="ghost danger" @click="discardNew(model.slot)">Discard</button>
          </header>

          <p v-if="detail?.controlEvents" class="muted warn">
            This pattern also holds {{ detail.controlEvents }} control
            {{ detail.controlEvents === 1 ? "event" : "events" }}, which the editor does not show yet.
          </p>

          <PatternEditor :key="model.slot" :model="model" />

          <div v-if="detail">
            <div class="label">Export</div>
            <div class="exports">
              <button :disabled="store.pending > 0" title="A Standard MIDI File at the bank tempo" @click="exportPattern(detail.index, 'smf', (b) => (rendering = b))">
                MIDI file…
              </button>
              <button :disabled="store.pending > 0" title="The unit plays the pattern and records it to one WAV" @click="exportPattern(detail.index, 'bounce', (b) => (rendering = b))">
                Bounce…
              </button>
              <button :disabled="store.pending > 0 || !detail.padsUsed.length" title="The unit records each pad the pattern plays to its own WAV" @click="exportPattern(detail.index, 'multipad', (b) => (rendering = b))">
                MULTIPAD…
              </button>
              <span v-if="rendering" class="muted rendering">
                <span class="spinner" />
                {{ store.transfer ? store.transfer.name : "Rendering" }} — the unit plays the pattern to record it, so this takes as long as it plays.
              </span>
            </div>
            <p v-if="model.dirty" class="muted warn export-note">Exports use the pattern as it is on the unit, without these edits.</p>
          </div>
        </template>
      </section>
    </div>
  </div>
</template>

<style scoped>
.patterns {
  height: 100%;
  display: flex;
  flex-direction: column;
  gap: 14px;
  padding: 14px;
  min-height: 0;
}

.body {
  flex: 1;
  min-height: 0;
  display: grid;
  /* The pattern list takes up to 45% of a narrow window, so the editor keeps room. */
  grid-template-columns: minmax(240px, min(380px, 45%)) minmax(0, 1fr);
  gap: 14px;
}

.left {
  display: flex;
  flex-direction: column;
  gap: 10px;
  outline: none;
}

.segmented {
  display: flex;
  border: 1px solid var(--line-strong);
  border-radius: 6px;
  overflow: hidden;
}

.segmented button {
  flex: 1;
  justify-content: center;
  border: none;
  border-radius: 0;
  background: transparent;
  color: var(--muted);
}

.segmented button.on {
  background: var(--teal-soft);
  color: var(--teal);
}

.uses {
  position: absolute;
  top: 7px;
  right: 9px;
  font-size: 11px;
  color: var(--accent);
}

.chains {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
}

.chains button {
  position: relative;
  min-width: 36px;
  justify-content: center;
  color: var(--faint);
}

.chains button.filled {
  color: var(--text);
  border-color: var(--teal);
}

.chains button.on {
  background: var(--teal-soft);
  color: var(--teal);
}

.dot {
  position: absolute;
  top: 4px;
  right: 4px;
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--accent);
}

.slot-name {
  font-size: 12px;
  color: var(--teal);
}

.slot-name.draft {
  color: var(--accent);
}

.detail {
  outline: none;
  min-height: 0;
  min-width: 0;
  overflow: auto;
  padding: 16px;
  display: flex;
  flex-direction: column;
  gap: 14px;
}

.detail > * {
  flex-shrink: 0;
}

.placeholder {
  margin: auto;
  display: flex;
  align-items: center;
  gap: 10px;
}

.placeholder.empty {
  flex-direction: column;
  gap: 14px;
}

.head {
  display: flex;
  align-items: center;
  gap: 22px;
}

.slot-label {
  font-size: 22px;
  font-weight: 600;
  color: var(--teal);
}

.state {
  font-size: 12px;
  color: var(--accent);
}

.spacer {
  flex: 1;
}

.warn {
  margin: 0;
  font-size: 12px;
}

.export-note {
  margin-top: 8px;
}

.exports {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
  margin-top: 8px;
}

.rendering {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 12px;
}

.facts {
  display: flex;
  gap: 24px;
}

.facts div {
  display: flex;
  flex-direction: column;
  gap: 2px;
}
</style>
