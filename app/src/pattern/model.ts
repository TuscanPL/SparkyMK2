// The pattern being edited: one in-memory copy that the step grid, the piano roll and the
// playhead all read, with undo and redo. Nothing here talks to the device.
import { computed, shallowRef } from "vue";
import type { Note, PadDetail, PatternDetail } from "../api";

/** Ticks per quarter note in every pattern file (docs/re/04-patterns.md). */
export const PPQ = 480;
/** Beats per bar the trailer can express: 1/4 to 7/4 (denominator always 4). */
export const TIME_SIGNATURES = [1, 2, 3, 4, 5, 6, 7];
export const MIN_BARS = 1;
/** A guess: the unit's own limit is not confirmed. */
export const MAX_BARS = 64;
/** The gate length is a u16 in the file. */
export const MAX_LENGTH = 0xffff;

export interface PatternNote {
  /** Stable within the session, for selection; not stored on the device. */
  readonly id: number;
  /** Pad within its bank, 0–15. */
  readonly pad: number;
  /** Bank, 0–9 = A–J. */
  readonly bank: number;
  readonly tick: number;
  /** Gate length in ticks, 1–65535. */
  readonly length: number;
  /** Note-on velocity, 1–127. */
  readonly velocity: number;
  /** 0 for a plain note, otherwise the chromatic pitch value. Not shown yet, but it stays
   * with the note, as do the next two. */
  readonly pitch: number;
  readonly offVelocity: number;
  readonly flags: number;
}

/** Everything undo covers. Never mutated: every edit makes a new one. */
export interface PatternDoc {
  readonly notes: readonly PatternNote[];
  readonly lengthTicks: number;
  readonly beatsPerBar: number;
  /** Pads shown as rows, as pad indices (bank × 16 + pad), sorted. Always includes every
   * pad a note plays; may hold more (pads added but not played yet). */
  readonly rows: readonly number[];
}

/** A note to add; without the hidden fields it gets what the unit records for a pad hit. */
export type NoteFields = Omit<PatternNote, "id" | "pitch" | "offVelocity" | "flags"> &
  Partial<Pick<PatternNote, "pitch" | "offVelocity" | "flags">>;

/** The pitch value of a chromatic note at the sample's own pitch; each step is a semitone
 * (measured on fw 5.52). */
const ORIGINAL_PITCH = 0x8d;
/** The unit's range, either way. */
export const MAX_SEMITONES = 12;
/** Semitones from the sample's own pitch, for a note's stored pitch value. */
export const semitones = (pitch: number) =>
  pitch ? Math.min(MAX_SEMITONES, Math.max(-MAX_SEMITONES, (pitch & 0x7f) - (ORIGINAL_PITCH & 0x7f))) : 0;
export const pitchOf = (semis: number) => ORIGINAL_PITCH + semis;

/** Set on a chromatic note that shares the pad's one voice (Mono, Legato), clear on one
 * that sounds together with others (Poly), as the unit records them. */
const ONE_VOICE = 0x80;
export const isPolyNote = (pitch: number) => pitch !== 0 && !(pitch & ONE_VOICE);
/** A pitch value marked for a Poly pad or for any other. */
export const voiced = (pitch: number, poly: boolean) =>
  !pitch ? 0 : poly ? pitch & ~ONE_VOICE : pitch | ONE_VOICE;

export const param = (d: PadDetail, name: string) => d.params.find((p) => p.name === name)?.value ?? 0;
/** Whether the pad's Chromatic mode lets its notes overlap. */
export const isPoly = (d: PadDetail) => (param(d, "mode-flags") & 16) !== 0;

const OFF_VELOCITY = 64;

let nextId = 1;

export const padIndex = (n: { pad: number; bank: number }) => n.bank * 16 + n.pad;
export const fromPadIndex = (index: number) => ({ pad: index % 16, bank: Math.floor(index / 16) });
export const ticksPerBar = (doc: { beatsPerBar: number }) => doc.beatsPerBar * PPQ;
export const barCount = (doc: PatternDoc) => doc.lengthTicks / ticksPerBar(doc);

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));

/** A note with its fields brought into the ranges the file can hold. */
export function makeNote(fields: NoteFields, id = nextId++): PatternNote {
  return Object.freeze({
    id,
    pad: clamp(Math.round(fields.pad), 0, 15),
    bank: clamp(Math.round(fields.bank), 0, 9),
    tick: Math.max(0, Math.round(fields.tick)),
    length: clamp(Math.round(fields.length), 1, MAX_LENGTH),
    velocity: clamp(Math.round(fields.velocity), 1, 127),
    pitch: fields.pitch ?? 0,
    offVelocity: fields.offVelocity ?? OFF_VELOCITY,
    flags: fields.flags ?? 0,
  });
}

/**
 * Make a plain note that arrives on a pad fit the notes already there. The unit plays
 * plain and chromatic notes as separate voices, so a pad with both overlaps itself
 * instead of cutting off (heard on fw 5.52).
 */
function fitPad(notes: readonly PatternNote[], f: NoteFields): NoteFields {
  if (f.pitch) return f;
  const chromatic = notes.some((n) => padIndex(n) === padIndex(f) && n.pitch);
  return chromatic ? { ...f, pitch: ORIGINAL_PITCH } : f;
}

/** Notes in play order: by tick, then pad. */
function sorted(notes: readonly PatternNote[]): PatternNote[] {
  return [...notes].sort((a, b) => a.tick - b.tick || padIndex(a) - padIndex(b) || a.id - b.id);
}

/** Make a doc consistent: notes sorted and inside the pattern, rows covering every pad. */
function normalise(doc: PatternDoc): PatternDoc {
  const notes = sorted(doc.notes.filter((n) => n.tick < doc.lengthTicks));
  const rows = [...new Set([...doc.rows, ...notes.map(padIndex)])].sort((a, b) => a - b);
  return Object.freeze({ ...doc, notes: Object.freeze(notes), rows: Object.freeze(rows) });
}

export function docFromDetail(d: PatternDetail): PatternDoc {
  return normalise({
    notes: d.notes.map((n) => makeNote({ ...n, ...fromPadIndex(n.pad) })),
    lengthTicks: Math.max(1, d.lengthTicks),
    beatsPerBar: d.beatsPerBar ?? 4,
    rows: d.padsUsed,
  });
}

export function emptyDoc(rows: number[] = [], bars = 4, beatsPerBar = 4): PatternDoc {
  return normalise({ notes: [], lengthTicks: bars * beatsPerBar * PPQ, beatsPerBar, rows });
}

// ---- Pure edits: each returns a new doc ----

export function addNotes(doc: PatternDoc, fields: NoteFields[]): { doc: PatternDoc; ids: number[] } {
  const added = fields.map((f) => makeNote(fitPad(doc.notes, f)));
  return { doc: normalise({ ...doc, notes: [...doc.notes, ...added] }), ids: added.map((n) => n.id) };
}

/** Make a pad's plain notes chromatic if it has any chromatic one, so they share a voice. */
export function unifyPad(doc: PatternDoc, pad: number): PatternDoc {
  const own = doc.notes.filter((n) => padIndex(n) === pad);
  if (!own.some((n) => n.pitch) || own.every((n) => n.pitch)) return doc;
  return updateNotes(doc, new Map(own.filter((n) => !n.pitch).map((n) => [n.id, { pitch: ORIGINAL_PITCH }])));
}

/** Mark every chromatic note for its pad's setting; `poly` answers undefined for a pad not
 * read yet, whose notes stay as they are. */
export function voiceNotes(doc: PatternDoc, poly: (pad: number) => boolean | undefined): PatternDoc {
  const changes = new Map<number, Partial<NoteFields>>();
  for (const n of doc.notes) {
    const pitch = voiced(n.pitch, poly(padIndex(n)) ?? isPolyNote(n.pitch));
    if (pitch !== n.pitch) changes.set(n.id, { pitch });
  }
  return updateNotes(doc, changes);
}

/** Whether a note on the pad carries on the one still sounding instead of starting the
 * sample again. */
export const isLegato = (d: PadDetail) => !isPoly(d) && (param(d, "mode-flags") & 8) !== 0;

export function removeNotes(doc: PatternDoc, ids: Iterable<number>): PatternDoc {
  const drop = new Set(ids);
  return normalise({ ...doc, notes: doc.notes.filter((n) => !drop.has(n.id)) });
}

/** Replace fields of the notes in `changes`, keeping their ids. */
export function updateNotes(doc: PatternDoc, changes: Map<number, Partial<NoteFields>>): PatternDoc {
  if (!changes.size) return doc;
  const staying = doc.notes.filter((n) => !changes.has(n.id));
  return normalise({
    ...doc,
    notes: doc.notes.map((n) => {
      const c = changes.get(n.id);
      if (!c) return n;
      const next = { ...n, ...c };
      return makeNote(padIndex(next) === padIndex(n) ? next : fitPad(staying, next), n.id);
    }),
  });
}

/** One step-grid cell: a pad row and the tick range of the step. */
export interface Cell {
  row: number;
  from: number;
  to: number;
}

/** Notes starting inside a cell. */
export const notesInCell = (doc: PatternDoc, c: Cell) =>
  doc.notes.filter((n) => padIndex(n) === c.row && n.tick >= c.from && n.tick < c.to);

/**
 * Fill or clear step-grid cells. Filling adds one note at the step's start, a step long,
 * where the cell holds none; clearing removes every note starting in the cell.
 */
export function paintCells(doc: PatternDoc, cells: Cell[], fill: boolean, velocity: number): PatternDoc {
  if (fill) {
    const fresh = cells.filter((c) => !notesInCell(doc, c).length);
    return addNotes(
      doc,
      fresh.map((c) => ({ ...fromPadIndex(c.row), tick: c.from, length: c.to - c.from, velocity })),
    ).doc;
  }
  return removeNotes(doc, cells.flatMap((c) => notesInCell(doc, c).map((n) => n.id)));
}

/** A new length. Notes starting at or after the new end are dropped (undo brings them back). */
export function setLength(doc: PatternDoc, lengthTicks: number): PatternDoc {
  return normalise({ ...doc, lengthTicks: Math.max(1, Math.round(lengthTicks)) });
}

/**
 * A new time signature, keeping the number of bars (so the pattern grows or shrinks).
 * Notes keep their ticks; they do not move to stay on the same beat of each bar.
 */
export function setBeatsPerBar(doc: PatternDoc, beatsPerBar: number): PatternDoc {
  const bars = Math.max(1, Math.round(barCount(doc)));
  return normalise({ ...doc, beatsPerBar, lengthTicks: bars * beatsPerBar * PPQ });
}

export function addRow(doc: PatternDoc, row: number): PatternDoc {
  return normalise({ ...doc, rows: [...doc.rows, row] });
}

/** Drop a row and every note on it. */
export function removeRow(doc: PatternDoc, row: number): PatternDoc {
  return normalise({ ...doc, rows: doc.rows.filter((r) => r !== row), notes: doc.notes.filter((n) => padIndex(n) !== row) });
}

// ---- The model: the current doc plus history ----

const HISTORY = 200;

export interface PatternModel {
  /** Pattern slot, 0–159, the pattern belongs to. */
  readonly slot: number;
  /** Bank tempo, BPM × 100, read with the pattern; the pattern itself has no tempo. */
  readonly bankTempo: number;
  /** Not on the device yet: made with New pattern. */
  readonly isNew: boolean;
  readonly doc: PatternDoc;
  readonly canUndo: boolean;
  readonly canRedo: boolean;
  /** Changed since it was loaded or last saved. */
  readonly dirty: boolean;
  /** Replace the doc as one undoable step; a doc equal by identity is ignored. */
  commit(next: PatternDoc): void;
  undo(): void;
  redo(): void;
  /** Take `doc` (by default the current one) as saved. */
  markSaved(doc?: PatternDoc): void;
  /** Back to the doc as loaded or last saved, as one undoable step. */
  revert(): void;
}

export function createModel(slot: number, initial: PatternDoc, opts: { bankTempo: number; isNew: boolean }): PatternModel {
  const doc = shallowRef(initial);
  const past = shallowRef<PatternDoc[]>([]);
  const future = shallowRef<PatternDoc[]>([]);
  const saved = shallowRef(initial);
  const isNew = shallowRef(opts.isNew);
  const canUndo = computed(() => past.value.length > 0);
  const canRedo = computed(() => future.value.length > 0);
  const dirty = computed(() => doc.value !== saved.value || isNew.value);

  const commit = (next: PatternDoc) => {
    if (next === doc.value) return;
    past.value = [...past.value.slice(-(HISTORY - 1)), doc.value];
    future.value = [];
    doc.value = next;
  };

  return {
    slot,
    bankTempo: opts.bankTempo,
    get isNew() {
      return isNew.value;
    },
    get doc() {
      return doc.value;
    },
    get canUndo() {
      return canUndo.value;
    },
    get canRedo() {
      return canRedo.value;
    },
    get dirty() {
      return dirty.value;
    },
    commit,
    undo() {
      const p = past.value;
      if (!p.length) return;
      future.value = [doc.value, ...future.value];
      doc.value = p[p.length - 1];
      past.value = p.slice(0, -1);
    },
    redo() {
      const [next, ...rest] = future.value;
      if (!next) return;
      past.value = [...past.value, doc.value];
      doc.value = next;
      future.value = rest;
    },
    markSaved(at?: PatternDoc) {
      saved.value = at ?? doc.value;
      isNew.value = false;
    },
    revert() {
      commit(saved.value);
    },
  };
}

// ---- Serialising ----

/** The plain form of a pattern, as `pattern_save` takes it. */
export interface SerialisedPattern {
  slot: number;
  ppq: number;
  lengthTicks: number;
  beatsPerBar: number;
  /** In play order. `pad` is the pad index, 0–159, as `pattern_detail` gives it. */
  notes: Note[];
}

export function serialise(model: PatternModel): SerialisedPattern {
  const d = model.doc;
  return {
    slot: model.slot,
    ppq: PPQ,
    lengthTicks: d.lengthTicks,
    beatsPerBar: d.beatsPerBar,
    notes: d.notes.map((n) => ({
      tick: n.tick,
      pad: padIndex(n),
      velocity: n.velocity,
      length: n.length,
      pitch: n.pitch,
      offVelocity: n.offVelocity,
      flags: n.flags,
    })),
  };
}
