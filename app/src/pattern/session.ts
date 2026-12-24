// What outlives one visit to the Patterns tab: unsaved edits per slot, the note
// clipboard, and Save.
import { ref } from "vue";
import { api, logLine } from "../api";
import { padLabel } from "../format";
import { handleError, loadPatterns, notify, store } from "../store";
import type { NoteFields, PatternModel } from "./model";
import { serialise } from "./model";

/** Patterns being edited, by project and slot, so leaving the tab keeps the edits. */
const drafts = new Map<string, PatternModel>();

const draftKey = (slot: number) => `${store.status?.project ?? -1}:${slot}`;

export const getDraft = (slot: number) => drafts.get(draftKey(slot));
export const setDraft = (model: PatternModel) => drafts.set(draftKey(model.slot), model);
export const dropDraft = (slot: number) => drafts.delete(draftKey(slot));
/** Slots of this project with unsaved edits. */
export const unsavedSlots = () =>
  [...drafts.values()].filter((m) => m.dirty && drafts.get(draftKey(m.slot)) === m).map((m) => m.slot);

/** Copied notes, with ticks counted from the earliest of them; shared by every pattern. */
export const clipboard: { notes: NoteFields[]; span: number } = { notes: [], span: 0 };

/** True while a save is writing to the device. */
export const saving = ref(false);

/** The project (1-based) a draft was opened in, from its key. */
function draftProject(model: PatternModel): number | null {
  for (const [key, m] of drafts) if (m === model) return Number(key.split(":")[0]);
  return null;
}

/**
 * Save the pattern to its slot on the SP-404MKII. The unit switches to another project
 * and back while the file is written (a few seconds), which is how it loads a new pattern
 * file; edits made on the unit and not saved there survive the switch.
 */
export async function savePattern(model: PatternModel): Promise<boolean> {
  if (saving.value) return false;
  const project = draftProject(model) ?? store.status?.project;
  if (!project || project < 1) {
    notify("Connect the SP-404MKII to save the pattern.");
    return false;
  }
  const data = serialise(model);
  const doc = model.doc;
  saving.value = true;
  try {
    await api.patternSave(project, model.slot, data.lengthTicks, data.beatsPerBar, data.notes);
    // Only what was sent counts as saved; edits made while it was writing stay unsaved.
    model.markSaved(doc);
    logLine("info", `pattern ${padLabel(model.slot)} saved to project ${project}: ${data.notes.length} notes`);
    notify(`Pattern ${padLabel(model.slot)} saved to the SP-404MKII.`, "info");
    await loadPatterns();
    return true;
  } catch (e) {
    handleError(e);
    return false;
  } finally {
    saving.value = false;
  }
}
