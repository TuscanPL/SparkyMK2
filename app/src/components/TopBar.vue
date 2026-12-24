<script setup lang="ts">
import { computed } from "vue";
import Icon from "./Icon.vue";
import logo from "../assets/sparkymk2.png";
import { bpm, storage } from "../format";
import { applyMonitor, disconnect, refresh, savePrefs, selectProject, store, type Tab } from "../store";

const tabs: { id: Tab; label: string }[] = [
  { id: "samples", label: "Samples" },
  { id: "patterns", label: "Patterns" },
  { id: "screens", label: "Screens" },
  { id: "library", label: "Library" },
  { id: "files", label: "Files" },
  { id: "settings", label: "Settings" },
];

const tempo = computed(() => {
  const s = store.status;
  if (!s) return "";
  return s.usesProjectTempo ? `${bpm(s.projectTempo)} BPM` : "Per bank";
});

/** Hearing the unit on the computer matters where pads and patterns are played. */
const showMonitor = computed(() => store.tab === "samples" || store.tab === "patterns");

const monitorTitle = computed(() => {
  if (store.monitor.error) return `Can't hear the SP-404MKII here: ${store.monitor.error}`;
  if (store.prefs.monitorSampler && store.monitor.on) return `Playing the SP-404MKII on ${store.monitor.on}. Click to stop.`;
  return "Hear the SP-404MKII on this computer, through the output chosen in Settings. Leave it off if you listen to the unit's own outputs.";
});

function toggleMonitor() {
  store.prefs.monitorSampler = !store.prefs.monitorSampler;
  savePrefs();
  void applyMonitor();
}

function onProject(event: Event) {
  selectProject(Number((event.target as HTMLSelectElement).value));
}
</script>

<template>
  <header class="topbar">
    <div class="brand">
      <img class="logo" :src="logo" alt="" width="26" height="26" />
      <span>SparkyMK2</span>
    </div>

    <nav v-if="store.connected" class="tabs">
      <button
        v-for="t in tabs"
        :key="t.id"
        :class="{ active: store.tab === t.id }"
        @click="store.tab = t.id"
      >
        {{ t.label }}
      </button>
    </nav>

    <div class="spacer" />

    <div v-if="store.connected && store.status" class="status">
      <label class="project">
        <span class="label">Project</span>
        <select :value="store.status.project" :disabled="store.switchingProject" @change="onProject">
          <option v-for="(name, i) in store.projects" :key="i" :value="i + 1">
            {{ String(i + 1).padStart(2, "0") }} · {{ name || "Unnamed" }}
          </option>
        </select>
        <span v-if="store.switchingProject" class="spinner" />
      </label>

      <div class="readout">
        <span class="label">Tempo</span>
        <span class="mono">{{ tempo }}</span>
      </div>
      <div class="readout free">
        <span class="label">Free</span>
        <span class="mono">{{ storage(store.status.freeKb) }}</span>
      </div>

      <button
        v-if="showMonitor"
        class="ghost monitor"
        :class="{ on: store.prefs.monitorSampler && !store.monitor.error, failed: store.prefs.monitorSampler && store.monitor.error }"
        :title="monitorTitle"
        :aria-pressed="store.prefs.monitorSampler"
        @click="toggleMonitor"
      >
        <Icon name="headphones" :size="15" />
        <span class="label">Monitor</span>
      </button>
      <span v-if="store.pending" class="saving muted"><span class="spinner" /> Saving</span>
      <button class="ghost icon" title="Reload from the device" @click="refresh">
        <Icon name="refresh" />
      </button>
      <div class="device">
        <span class="dot" />
        <span class="mono">{{ store.status.port }}</span>
        <button class="ghost small" @click="disconnect">Disconnect</button>
      </div>
    </div>
  </header>
</template>

<style scoped>
.topbar {
  min-height: 52px;
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 8px 16px;
  padding: 6px 14px;
  white-space: nowrap;
  overflow: hidden;
  border-bottom: 1px solid var(--line);
  background: var(--bar);
}

.brand {
  display: flex;
  align-items: center;
  gap: 8px;
  font-weight: 650;
  letter-spacing: 0.01em;
}

.logo {
  width: 26px;
  height: 26px;
  display: block;
}

.tabs {
  display: flex;
  gap: 2px;
  padding: 3px;
  background: var(--panel);
  border: 1px solid var(--line);
  border-radius: 8px;
}

.tabs button {
  border: none;
  background: transparent;
  color: var(--muted);
  padding: 5px 14px;
}

.tabs button.active {
  background: var(--panel-2);
  color: var(--text);
  box-shadow: inset 0 -2px 0 var(--accent);
}

.spacer {
  flex: 1;
}

/* Project, readouts and device: one group, so when the window is too narrow for one row
   it moves to a second row whole rather than being cut off. */
.status {
  display: flex;
  align-items: center;
  gap: 16px;
  margin-left: auto;
}

.monitor {
  display: flex;
  align-items: center;
  gap: 6px;
  color: var(--muted);
}

.monitor .label {
  color: inherit;
}

.monitor.on {
  color: var(--accent);
}

.monitor.failed {
  color: var(--danger, #e5534b);
}

.project {
  display: flex;
  align-items: center;
  gap: 8px;
}

.project select {
  width: 200px;
  text-overflow: ellipsis;
}

.readout {
  display: flex;
  flex-direction: column;
  line-height: 1.15;
}

.icon {
  padding: 6px;
}

.saving {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12.5px;
}

.device {
  display: flex;
  align-items: center;
  gap: 8px;
  padding-left: 12px;
  border-left: 1px solid var(--line);
  color: var(--muted);
}

.dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: var(--ok);
  box-shadow: 0 0 8px color-mix(in srgb, var(--ok) 60%, transparent);
}

.small {
  padding: 4px 8px;
  font-size: 12px;
}

/* Narrower windows (tiling window managers give out all sorts of sizes) drop the least
   needed parts first: the port name, then the free space, then labels the icons stand in
   for, then the tempo. Below about 800px the status group wraps to a second row. */
@media (max-width: 1400px) {
  .device .mono,
  .project .label {
    display: none;
  }
}

@media (max-width: 1200px) {
  .readout.free {
    display: none;
  }

  .project select {
    width: 160px;
  }
}

@media (max-width: 1120px) {
  .topbar,
  .status {
    column-gap: 12px;
  }

  .brand span,
  .monitor .label {
    display: none;
  }

  .tabs button {
    padding: 5px 9px;
  }

  .project select {
    width: 140px;
  }
}

@media (max-width: 880px) {
  .readout {
    display: none;
  }
}
</style>
