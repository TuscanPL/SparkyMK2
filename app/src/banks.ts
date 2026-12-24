// The bank library: whole banks (samples, pad settings, tempo, volume, patterns) kept in
// a folder on the computer, to load into any bank of the current project.
import { reactive } from "vue";
import { api, errorText, type BankEntry } from "./api";
import { BANK_LETTERS } from "./format";
import { ask, notify, promptText, refresh, store } from "./store";

export const bankLibrary = reactive({
  dir: "",
  entries: [] as BankEntry[],
  skipped: [] as string[],
  loading: false,
  loaded: false,
  /** Saving or loading a bank: the device is busy until it ends. */
  busy: false,
});

async function libraryDir(): Promise<string> {
  return (bankLibrary.dir ||= await api.bankLibraryDefaultDir());
}

const plural = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`;

export async function loadBankLibrary() {
  bankLibrary.loading = true;
  try {
    const library = await api.bankLibraryList(await libraryDir());
    bankLibrary.dir = library.dir;
    bankLibrary.entries = library.entries;
    bankLibrary.skipped = library.skipped;
    bankLibrary.loaded = true;
  } catch (e) {
    notify(errorText(e));
  } finally {
    bankLibrary.loading = false;
  }
}

function put(entry: BankEntry, replacing?: string) {
  const entries = bankLibrary.entries.filter((e) => e.name !== entry.name && e.name !== replacing).concat([entry]);
  bankLibrary.entries = entries.sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase()));
}

/** Save bank `bank` (0 = A) of the current project. Resolves with the entry, or null. */
export async function saveBankToLibrary(bank: number): Promise<BankEntry | null> {
  const status = store.status;
  if (!status) return null;
  const letter = BANK_LETTERS[bank];
  const project = store.projects[status.project - 1] || `Project ${status.project}`;
  const name = await promptText(
    `Save bank ${letter} to the library`,
    "Its samples, pad settings, tempo, volume and 16 patterns are copied to the computer. The bank on the SP-404MKII stays as it is.",
    `${project} ${letter}`,
    "Save",
  );
  if (!name) return null;
  bankLibrary.busy = true;
  store.pending++;
  try {
    const entry = await api.bankLibrarySave(await libraryDir(), bank, name);
    put(entry);
    notify(
      `Bank ${letter} saved to the library as "${entry.name}": ${plural(entry.pads.length, "sample")}, ${plural(entry.patterns.length, "pattern")}`,
      "info",
    );
    return entry;
  } catch (e) {
    notify(errorText(e));
    return null;
  } finally {
    store.pending--;
    store.transfer = null;
    bankLibrary.busy = false;
  }
}

/** Load an entry into bank `bank` (0 = A) of the current project, replacing the bank. */
export async function loadBankFromLibrary(entry: BankEntry, bank: number): Promise<boolean> {
  const status = store.status;
  if (!status) return false;
  const letter = BANK_LETTERS[bank];
  const foreign = entry.patterns.reduce((n, p) => n + p.foreign, 0);
  const allForeign = entry.patterns.filter((p) => p.notes === 0).length;
  const lines = [
    `Every sample and pattern now in bank ${letter} of project ${status.project} is erased, and "${entry.name}" takes its place: ${plural(entry.pads.length, "sample")} with their pad settings, the bank's tempo and volume, and ${plural(entry.patterns.length, "pattern")}.`,
  ];
  if (foreign)
    lines.push(
      `${plural(foreign, "note")} in the patterns play pads of other banks and are left out${allForeign ? `, which leaves ${plural(allForeign, "pattern")} empty, so ${allForeign === 1 ? "it is" : "they are"} not loaded` : ""}.`,
    );
  if (entry.patterns.length)
    lines.push("The SP-404MKII switches to another project and back to load the patterns; playback stops meanwhile.");
  const answer = await ask(`Replace bank ${letter} with "${entry.name}"?`, lines.join("\n\n"), [
    { label: "Cancel", value: "cancel" },
    { label: `Replace bank ${letter}`, value: "ok", kind: "danger" },
  ]);
  if (answer !== "ok") return false;
  bankLibrary.busy = true;
  store.pending++;
  for (let i = 0; i < 16; i++) store.working[bank * 16 + i] = "Loading";
  let done = false;
  try {
    const summary = await api.bankLibraryLoad(await libraryDir(), entry.name, bank);
    done = true;
    const left = summary.droppedNotes ? `; ${plural(summary.droppedNotes, "note")} on other banks left out` : "";
    notify(
      `"${entry.name}" loaded into bank ${letter}: ${plural(summary.pads, "sample")}, ${plural(summary.patterns, "pattern")}${left}`,
      "info",
    );
  } catch (e) {
    notify(errorText(e));
  } finally {
    store.pending--;
    store.transfer = null;
    for (let i = 0; i < 16; i++) delete store.working[bank * 16 + i];
    bankLibrary.busy = false;
  }
  // Reload even after a failure: a load stopped halfway has still changed the bank.
  await refresh();
  return done;
}

export async function renameBankEntry(entry: BankEntry, to: string): Promise<BankEntry | null> {
  try {
    const renamed = await api.bankLibraryRename(await libraryDir(), entry.name, to);
    put(renamed, entry.name);
    return renamed;
  } catch (e) {
    notify(errorText(e));
    return null;
  }
}

export async function deleteBankEntry(entry: BankEntry): Promise<boolean> {
  const answer = await ask(
    `Delete "${entry.name}"?`,
    "Its folder is removed from the bank library. Banks already loaded from it on the SP-404MKII stay as they are.",
    [
      { label: "Cancel", value: "cancel" },
      { label: "Delete", value: "ok", kind: "danger" },
    ],
  );
  if (answer !== "ok") return false;
  try {
    await api.bankLibraryDelete(await libraryDir(), entry.name);
    bankLibrary.entries = bankLibrary.entries.filter((e) => e.name !== entry.name);
    return true;
  } catch (e) {
    notify(errorText(e));
    return false;
  }
}

/** Write an entry as one zip file at `to`, to share it. */
export async function exportBankEntry(entry: BankEntry, to: string) {
  try {
    const path = await api.bankLibraryExport(await libraryDir(), entry.name, to);
    notify(`Saved ${path}`, "info");
  } catch (e) {
    notify(errorText(e));
  }
}

/** Add a bank someone shared: a zip, or a bank folder. Resolves with the new entry, or null. */
export async function importBankEntry(from: string): Promise<BankEntry | null> {
  try {
    const entry = await api.bankLibraryImport(await libraryDir(), from);
    put(entry);
    notify(`Added "${entry.name}" to the bank library`, "info");
    return entry;
  } catch (e) {
    notify(errorText(e));
    return null;
  }
}
