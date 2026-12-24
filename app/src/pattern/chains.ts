// Pattern chains: the project's 16 chains as read from the unit, unsaved edits to them
// with undo, and Save.
import { computed, reactive, ref } from "vue";
import { api, logLine, type Chain } from "../api";
import { handleError, notify, store } from "../store";

/** Both limits are the unit's. */
export const CHAINS = 16;
export const MAX_STEPS = 16;

/** Which half of the Patterns tab shows, and the chain open in it; kept while the app runs. */
export const chainView = reactive({ open: false, index: 0 });

const EMPTY: Chain = Object.freeze({ repeat: "All", steps: [] });

/** Edits to one chain: every state since it was opened, and where undo stands. */
interface Draft {
  states: Chain[];
  at: number;
}

const saved = ref<(Chain | null)[]>([]);
const drafts = reactive(new Map<string, Draft>());
export const chainsLoading = ref(false);
export const chainSaving = ref(false);

const project = () => store.status?.project ?? -1;
const key = (index: number) => `${project()}:${index}`;
const same = (a: Chain, b: Chain) => a.repeat === b.repeat && a.steps.join() === b.steps.join();

const savedChain = (index: number): Chain => saved.value[index] ?? EMPTY;
export function chainAt(index: number): Chain {
  const d = drafts.get(key(index));
  return d ? d.states[d.at] : savedChain(index);
}
/** Whether a chain differs from the unit's. Only the order counts when there is none. */
export function chainDirty(index: number): boolean {
  const now = chainAt(index);
  return saved.value[index] ? !same(now, savedChain(index)) : now.steps.length > 0;
}
export const chainOnUnit = (index: number) => !!saved.value[index];

export const canUndo = computed(() => (drafts.get(key(chainView.index))?.at ?? 0) > 0);
export const canRedo = computed(() => {
  const d = drafts.get(key(chainView.index));
  return !!d && d.at < d.states.length - 1;
});

/** Change the open chain. */
export function editChain(change: Partial<Chain>) {
  const now = chainAt(chainView.index);
  const next = { repeat: now.repeat, steps: now.steps, ...change };
  if (next.steps.length > MAX_STEPS || same(now, next)) return;
  const k = key(chainView.index);
  const d = drafts.get(k) ?? { states: [now], at: 0 };
  drafts.set(k, { states: [...d.states.slice(0, d.at + 1), next], at: d.at + 1 });
}

export function undoChain(by: -1 | 1) {
  const d = drafts.get(key(chainView.index));
  if (d && d.states[d.at + by]) d.at += by;
}

export const revertChain = () => editChain(savedChain(chainView.index));

let request = 0;
export async function loadChains() {
  const token = ++request;
  chainsLoading.value = true;
  try {
    const list = await api.chains();
    if (token === request) saved.value = list;
  } catch (e) {
    if (token === request) handleError(e);
  } finally {
    if (token === request) chainsLoading.value = false;
  }
}
export function forgetChains() {
  request++;
  chainsLoading.value = false;
  saved.value = [];
}

/** Save the open chain. The unit switches to another project and back to load it. */
export async function saveChain(): Promise<void> {
  if (chainSaving.value) return;
  const index = chainView.index;
  const chain = chainAt(index);
  const to = project();
  if (to < 1) return notify("Connect the SP-404MKII to save the chain.");
  chainSaving.value = true;
  try {
    await api.chainSave(to, index, chain);
    const n = chain.steps.length;
    logLine("info", `chain ${index + 1} of project ${to} ${n ? `saved: ${n} patterns` : "deleted"}`);
    notify(n ? `Chain ${index + 1} saved to the SP-404MKII.` : `Chain ${index + 1} deleted from the SP-404MKII.`, "info");
    if (project() === to) await loadChains();
  } catch (e) {
    handleError(e);
  } finally {
    chainSaving.value = false;
  }
}
