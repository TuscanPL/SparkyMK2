<script setup lang="ts">
// The bank library: banks kept on the computer, to load into any bank of the current
// project. Saving happens here or from Samples → Import & export.
import { computed, ref, watch } from "vue";
import { open, save as saveDialog } from "@tauri-apps/plugin-dialog";
import EditableName from "../components/EditableName.vue";
import Icon from "../components/Icon.vue";
import { errorText, type BankEntry } from "../api";
import {
  bankLibrary,
  deleteBankEntry,
  exportBankEntry,
  importBankEntry,
  loadBankFromLibrary,
  loadBankLibrary,
  renameBankEntry,
  saveBankToLibrary,
} from "../banks";
import { BANK_LETTERS, PAD_ROWS, bpm, storage } from "../format";
import { notify, store } from "../store";

const filter = ref("");
const selectedName = ref<string | null>(null);
/** The bank of the current project to save, and the one to load into. */
const saveFrom = ref(store.bank);
const loadInto = ref(store.bank);

if (!bankLibrary.loaded && !bankLibrary.loading) loadBankLibrary();

const shown = computed(() => {
  const q = filter.value.trim().toLowerCase();
  return q ? bankLibrary.entries.filter((e) => e.name.toLowerCase().includes(q)) : bankLibrary.entries;
});
const selected = computed(() => bankLibrary.entries.find((e) => e.name === selectedName.value) ?? null);
watch(selected, (entry) => {
  if (!entry && selectedName.value) selectedName.value = null;
});

const padNames = computed(() => new Map(selected.value?.pads.map((p) => [p.pad, p.name]) ?? []));
const foreign = computed(() => selected.value?.patterns.reduce((n, p) => n + p.foreign, 0) ?? 0);

const status = computed(() => store.status);
const targetProtected = computed(() => status.value?.banks[loadInto.value]?.protected ?? false);
const loadBlock = computed(() => {
  if (!store.connected || !status.value) return "Connect the SP-404MKII to load a bank";
  if (bankLibrary.busy) return "A bank is being saved or loaded";
  if (targetProtected.value) return `Bank ${BANK_LETTERS[loadInto.value]} is protected (Settings → Banks)`;
  return null;
});

const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;

async function save() {
  const entry = await saveBankToLibrary(saveFrom.value);
  if (entry) selectedName.value = entry.name;
}

async function load() {
  if (selected.value && !loadBlock.value) await loadBankFromLibrary(selected.value, loadInto.value);
}

async function rename(to: string) {
  if (!selected.value) return;
  const renamed = await renameBankEntry(selected.value, to);
  if (renamed) selectedName.value = renamed.name;
}

async function remove() {
  if (selected.value && (await deleteBankEntry(selected.value))) selectedName.value = null;
}

async function exportEntry() {
  const entry = selected.value;
  if (!entry) return;
  try {
    const to = await saveDialog({
      defaultPath: `${entry.name}.zip`,
      title: `Export "${entry.name}"`,
      filters: [{ name: "Zip file", extensions: ["zip"] }],
    });
    if (to) await exportBankEntry(entry, to.toLowerCase().endsWith(".zip") ? to : `${to}.zip`);
  } catch (e) {
    notify(errorText(e));
  }
}

async function importZip() {
  try {
    const from = await open({
      title: "Import a shared bank",
      filters: [{ name: "Zip file", extensions: ["zip", "ZIP"] }],
    });
    if (typeof from !== "string") return;
    const entry = await importBankEntry(from);
    if (entry) selectedName.value = entry.name;
  } catch (e) {
    notify(errorText(e));
  }
}

const describe = (e: BankEntry) =>
  `${plural(e.pads.length, "sample")} · ${plural(e.patterns.length, "pattern")} · ${bpm(e.tempo)} BPM`;
</script>

<template>
  <div class="library">
    <div class="toolbar">
      <input v-model="filter" class="search" placeholder="Search the bank library" />
      <div class="spacer" />
      <label class="save" title="Copy a bank of the current project to the library">
        <span class="muted">Save bank</span>
        <select v-model="saveFrom" :disabled="!status">
          <option v-for="(b, i) in status?.banks ?? []" :key="b.letter" :value="i">{{ b.letter }}</option>
        </select>
        <button :disabled="!store.connected || bankLibrary.busy" @click="save">Save to library…</button>
      </label>
      <button title="Add a bank someone shared as a .zip file" @click="importZip">Import .zip…</button>
      <button class="ghost" title="Read the library folder again" :disabled="bankLibrary.loading" @click="loadBankLibrary">
        <Icon name="refresh" />
      </button>
    </div>

    <div class="body">
      <div class="entries">
        <div v-if="bankLibrary.loading && !bankLibrary.entries.length" class="muted loading">
          <span class="spinner" /> Reading the library…
        </div>
        <div v-else-if="!bankLibrary.entries.length" class="empty muted">
          <p>The bank library is empty.</p>
          <p>
            Save a bank here or from Samples → Import &amp; export: its samples, pad settings, tempo, volume and patterns are
            copied to the computer. Load it later into any bank of any project.
          </p>
        </div>
        <p v-else-if="!shown.length" class="muted">Nothing matches "{{ filter }}".</p>

        <div class="list">
          <button
            v-for="entry in shown"
            :key="entry.path"
            class="item"
            :class="{ active: selectedName === entry.name }"
            @click="selectedName = entry.name"
          >
            <span class="name">{{ entry.name }}</span>
            <span class="muted meta">{{ describe(entry) }}</span>
            <span class="muted meta">Bank {{ entry.bank }} of {{ entry.project || "a project" }}</span>
          </button>
        </div>

        <details v-if="bankLibrary.skipped.length" class="skipped muted">
          <summary>{{ bankLibrary.skipped.length }} folders could not be read</summary>
          <ul>
            <li v-for="why in bankLibrary.skipped" :key="why">{{ why }}</li>
          </ul>
        </details>
        <p class="muted where">
          Library folder: <span class="mono">{{ bankLibrary.dir }}</span>. Each bank is a folder of WAV files, its
          patterns and a <span class="mono">bank.json</span>; Export as .zip packs one up to share.
        </p>
      </div>

      <aside v-if="selected" class="detail panel">
        <EditableName :value="selected.name" :max-length="80" @commit="rename" />
        <div class="muted small">
          Bank {{ selected.bank }} of {{ selected.project || "a project" }} · {{ bpm(selected.tempo) }} BPM · volume
          {{ selected.volume }} · {{ storage(selected.bytes / 1024) }}
        </div>

        <div class="small-label muted">Pads</div>
        <div class="pads">
          <template v-for="row in PAD_ROWS" :key="row[0]">
            <div
              v-for="pad in row"
              :key="pad"
              class="pad"
              :class="{ empty: !padNames.has(pad) }"
              :title="padNames.get(pad) ?? 'Empty'"
            >
              <span class="num">{{ pad }}</span>
              <span class="pname">{{ padNames.get(pad) ?? "" }}</span>
            </div>
          </template>
        </div>

        <div class="small-label muted">Patterns</div>
        <div v-if="!selected.patterns.length" class="muted small">None</div>
        <ul v-else class="patterns">
          <li v-for="p in selected.patterns" :key="p.pad" :class="{ gone: !p.notes }">
            <span class="mono">{{ selected.bank }}{{ p.pad }}</span>
            <span class="muted">
              {{ plural(p.notes, "note") }}<template v-if="p.foreign">, {{ p.foreign }} on other banks</template>
            </span>
          </li>
        </ul>
        <p v-if="foreign" class="muted small hint">
          Notes on other banks' pads are left out when loading, since their sounds aren't in this bank.
        </p>

        <div class="load">
          <label>
            <span class="muted">Load into bank</span>
            <select v-model="loadInto" :disabled="!status">
              <option v-for="(b, i) in status?.banks ?? []" :key="b.letter" :value="i">
                {{ b.letter }}{{ b.protected ? " (protected)" : "" }}
              </option>
            </select>
          </label>
          <button class="primary" :disabled="!!loadBlock" :title="loadBlock ?? 'Replaces the whole bank on the SP-404MKII'" @click="load">
            Load into bank {{ BANK_LETTERS[loadInto] }}…
          </button>
          <span v-if="status" class="muted small">Project {{ status.project }}, the one open on the unit</span>
        </div>
        <div class="actions">
          <button title="Save the bank as one .zip file to send to others; they add it with Import .zip…" @click="exportEntry">Export as .zip…</button>
          <button class="danger" @click="remove">Delete</button>
        </div>
      </aside>
    </div>
  </div>
</template>

<style scoped>
.library {
  height: 100%;
  display: flex;
  flex-direction: column;
  gap: 12px;
  padding: 14px;
  min-height: 0;
}

.toolbar,
.save,
.load label {
  display: flex;
  align-items: center;
  gap: 8px;
}

/* A narrow window wraps the toolbar instead of pushing buttons out of sight. */
.toolbar {
  flex-wrap: wrap;
}

.search {
  width: 260px;
}

.spacer {
  flex: 1;
}

.body {
  flex: 1;
  min-height: 0;
  display: flex;
  gap: 16px;
}

.entries {
  flex: 1;
  min-width: 0;
  overflow: auto;
  display: flex;
  flex-direction: column;
  gap: 16px;
}

.loading {
  display: flex;
  align-items: center;
  gap: 8px;
}

.empty p {
  margin: 0 0 8px;
  max-width: 560px;
}

.list {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
  gap: 10px;
}

.item {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 4px;
  padding: 10px;
  border-color: var(--line);
  background: var(--panel-2);
  text-align: left;
  min-width: 0;
}

.item.active {
  border-color: var(--accent);
  box-shadow: 0 0 0 2px var(--accent-soft);
}

.item .name,
.item .meta {
  max-width: 100%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.item .meta,
.small,
.small-label,
.skipped,
.where {
  font-size: 12px;
}

.where,
.hint {
  margin: 0;
}

.detail {
  width: 320px;
  flex: none;
  padding: 14px;
  display: flex;
  flex-direction: column;
  gap: 10px;
  overflow: auto;
}

.pads {
  display: grid;
  grid-template-columns: repeat(4, 1fr);
  gap: 4px;
}

.pad {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
  padding: 4px 5px;
  border: 1px solid var(--line-strong);
  border-radius: 6px;
  font-size: 11px;
}

.pad.empty {
  border-style: dashed;
  border-color: var(--line);
}

.pad .num {
  color: var(--muted);
}

.pad .pname {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  min-height: 1.2em;
}

.patterns {
  margin: 0;
  padding: 0;
  list-style: none;
  display: flex;
  flex-direction: column;
  gap: 2px;
  font-size: 12px;
}

.patterns li {
  display: flex;
  gap: 8px;
}

/* A pattern with only other banks' notes, which a load leaves out. */
.patterns li.gone {
  text-decoration: line-through;
  opacity: 0.6;
}

.load,
.actions {
  display: flex;
  flex-direction: column;
  gap: 6px;
}
</style>
