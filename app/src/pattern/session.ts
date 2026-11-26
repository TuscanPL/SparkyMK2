// What outlives one visit to the Patterns tab: unsaved edits per slot, the note
// clipboard, and Save (a stub until the pattern file writer is wired in).
import { logLine } from "../api";
import { padLabel } from "../format";
import { notify, store } from "../store";
import type { NoteFields, PatternModel } from "./model";
import { serialise, type SerialisedPattern } from "./model";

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

/**
 * Save the pattern. For now this only serialises it and writes it to the diagnostic log
 * and the console: the PTN file writer is being built in crates/sp404-formats, and the
 * Tauri command that writes to the device comes with it.
 */
export async function savePattern(model: PatternModel): Promise<SerialisedPattern> {
  const data = serialise(model);
  const json = JSON.stringify(data);
  console.info(`savePattern ${padLabel(model.slot)}`, data);
  logLine("info", `savePattern (stub) ${padLabel(model.slot)}: ${json.length} bytes, ${data.notes.length} notes`);
  model.markSaved();
  notify(`Pattern ${padLabel(model.slot)} kept in the app; writing it to the SP-404MKII is not built yet.`, "info");
  return data;
}
