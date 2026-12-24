<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import Icon from "./Icon.vue";
import { padLabel } from "../format";
import { THEME_CHANGED } from "../theme";
import {
  PPQ,
  addNotes,
  notesInCell,
  padIndex,
  paintCells,
  removeNotes,
  ticksPerBar,
  updateNotes,
  fromPadIndex,
  MAX_SEMITONES,
  isPolyNote,
  pitchOf,
  semitones,
  type Cell,
  type NoteFields,
  type PatternDoc,
  type PatternNote,
} from "../pattern/model";
import { NOTE_NAMES, nearest, pitchClass, stepBy, stepsBetween } from "../pattern/scale";
import { store } from "../store";

const props = defineProps<{
  doc: PatternDoc;
  /** Step grid for quick programming, piano roll for lengths and placement, or keys: one
   * pad's notes by pitch. */
  mode: "grid" | "roll" | "keys";
  /** Grid step in ticks: the step-grid resolution and the roll's snap. */
  grid: number;
  snap: boolean;
  selection: ReadonlySet<number>;
  /** Velocity for notes added here. */
  velocity: number;
  playing: boolean;
  /** Where play starts when stopped. */
  cue: number;
  /** The playhead now, read every frame while playing. */
  position: () => number;
  /** Rows whose pad is sounding, lit for a moment. */
  lit: ReadonlySet<number>;
  /** The pad picked for the toolbar's Gate switch. */
  active: number | null;
  /** How long a hit at the sample's own pitch sounds on each Gate-off pad, in ticks,
   * whatever its note's length, and whether the pad is Legato. */
  ring: ReadonlyMap<number, { ticks: number; legato: boolean }>;
  /** Take the height given, with rows as tall as fit, instead of the rows' own height. */
  fill: boolean;
  /** Pitches notes may take in keys mode, lowest first. */
  scale: readonly number[];
}>();

const emit = defineEmits<{
  commit: [doc: PatternDoc];
  select: [ids: Set<number>];
  seek: [tick: number];
  audition: [row: number];
  activate: [row: number];
  key: [semitones: number];
  removeRow: [row: number];
}>();

const RULER = 22;
/** Row height, and its range when the rows share out a filled window. */
const ROW_NORMAL = 24;
const ROW_FILL_MIN = 30;
/** Keys: 25 rows, so lower ones. */
const KEY_ROW = 18;
const ROW_FILL_MAX = 72;
const VEL_GAP = 8;
const VEL = 72;
const BAR_H = 8;
const EDGE_PX = 6;
/** Closest zoom: this many pixels per tick (480 px a beat). */
const MAX_PX_PER_TICK = 1;

const wrap = ref<HTMLDivElement | null>(null);
const canvas = ref<HTMLCanvasElement | null>(null);
const width = ref(600);
let observer: ResizeObserver | undefined;

/** Semitones, top key first. */
const KEYS = Array.from({ length: 2 * MAX_SEMITONES + 1 }, (_, i) => MAX_SEMITONES - i);
const keys = computed(() => props.mode === "keys");
/** What each row stands for: a pad, or in keys mode a pitch in semitones. */
const rows = computed<readonly number[]>(() => (!keys.value ? props.doc.rows : props.active === null ? [] : KEYS));
const rowValue = (n: PatternNote) => (keys.value ? semitones(n.pitch) : padIndex(n));
/** Keys mode shows one pad's notes only. */
const visible = (n: PatternNote) => !keys.value || padIndex(n) === props.active;

const inScale = computed(() => new Set(props.scale));
const isBlack = (semis: number) => [1, 3, 6, 8, 10].includes(pitchClass(semis));
/** Named as on the unit's MIDI chart: the sample's own pitch is C3. */
const keyName = (semis: number) => `${NOTE_NAMES[pitchClass(semis)]}${3 + Math.floor(semis / 12)}`;
/** Every pitch allowed: shade the rows as piano keys rather than by scale. */
const allKeys = computed(() => props.scale.length === KEYS.length);
const signed = (semis: number) => (semis > 0 ? `+${semis}` : `−${-semis}`);
const roll = ref<HTMLDivElement | null>(null);
const rollHeight = ref(0);
const rowH = computed(() => {
  const least = keys.value ? KEY_ROW : props.fill ? ROW_FILL_MIN : ROW_NORMAL;
  if (!props.fill || !rows.value.length) return least;
  const room = rollHeight.value - RULER - VEL_GAP - VEL - BAR_H;
  return Math.min(ROW_FILL_MAX, Math.max(least, Math.floor(room / rows.value.length)));
});
const rowsHeight = computed(() => rows.value.length * rowH.value);
const velTop = computed(() => RULER + rowsHeight.value + VEL_GAP);
const height = computed(() => velTop.value + VEL + BAR_H);

/** Zoom over the fitted view (1 = whole pattern in view) and the tick at the left edge. */
const zoom = ref(1);
const scroll = ref(0);
const fitPx = () => width.value / Math.max(1, props.doc.lengthTicks);
const pxPerTick = () => fitPx() * zoom.value;
const visibleTicks = () => width.value / pxPerTick();
const xOf = (tick: number) => (tick - scroll.value) * pxPerTick();
const tickOf = (x: number) => scroll.value + x / pxPerTick();
const zoomed = computed(() => zoom.value > 1.0001);

function clampScroll() {
  scroll.value = Math.min(Math.max(0, scroll.value), Math.max(0, props.doc.lengthTicks - visibleTicks()));
}

/** Zoom by `factor` around `x` (pixels from the left), the middle by default. */
function zoomBy(factor: number, x = width.value / 2) {
  const at = tickOf(x);
  const max = MAX_PX_PER_TICK / fitPx();
  zoom.value = Math.min(Math.max(1, zoom.value * factor), Math.max(1, max));
  scroll.value = at - x / pxPerTick();
  clampScroll();
  schedule();
}

function fit() {
  zoom.value = 1;
  scroll.value = 0;
  schedule();
}

// ---- Drag state; `preview` is the doc as the drag would leave it ----

type Drag =
  | { kind: "seek" }
  | { kind: "paint"; fill: boolean; row: number; lastStep: number; cells: Map<string, Cell>; base: PatternDoc }
  | {
      kind: "move" | "resize";
      x0: number;
      y0: number;
      anchor: PatternNote;
      ids: Set<number>;
      base: PatternDoc;
      moved: boolean;
      /** Shift-click on a selected note: deselect it if the pointer does not move. */
      toggleOff: boolean;
    }
  | { kind: "marquee"; x0: number; y0: number; x1: number; y1: number; keep: Set<number> }
  | { kind: "velocity"; anchor: PatternNote; ids: Set<number>; base: PatternDoc };

let drag: Drag | null = null;
const preview = shallowRef<PatternDoc | null>(null);
const shown = () => preview.value ?? props.doc;
const cursor = ref("");
/** Length of the last note placed or resized, for the next note added by a click. */
let lastLength = 0;

const snapOn = (e: { altKey: boolean }) => props.snap && !e.altKey;
const snapTick = (t: number, e: { altKey: boolean }) => (snapOn(e) ? Math.round(t / props.grid) * props.grid : Math.round(t));

function local(e: PointerEvent | MouseEvent | WheelEvent) {
  const r = canvas.value!.getBoundingClientRect();
  return { x: e.clientX - r.left, y: e.clientY - r.top };
}

const rowAt = (y: number) => {
  const r = Math.floor((y - RULER) / rowH.value);
  return y >= RULER && r >= 0 && r < rows.value.length ? r : -1;
};

function noteRect(n: PatternNote) {
  const r = rows.value.indexOf(rowValue(n));
  const x = xOf(n.tick);
  const w = Math.max(3, n.length * pxPerTick());
  return { x, y: RULER + r * rowH.value + 3, w, h: rowH.value - 6 };
}

/** The note under a point in the roll, the latest-starting one when they overlap. */
function noteAt(x: number, y: number): PatternNote | null {
  const r = rowAt(y);
  if (r < 0) return null;
  const row = rows.value[r];
  const notes = shown().notes;
  for (let i = notes.length - 1; i >= 0; i--) {
    const n = notes[i];
    if (!visible(n) || rowValue(n) !== row) continue;
    const b = noteRect(n);
    if (x >= b.x && x <= b.x + b.w) return n;
  }
  return null;
}

/** The velocity stem nearest a point, selected ones first. */
function stemAt(x: number): PatternNote | null {
  let best: PatternNote | null = null;
  let bestD = 7;
  for (const n of shown().notes) {
    if (!visible(n)) continue;
    const d = Math.abs(xOf(n.tick) - x) - (props.selection.has(n.id) ? 2 : 0);
    if (d < bestD) {
      bestD = d;
      best = n;
    }
  }
  return best;
}

const isEdge = (n: PatternNote, x: number) => {
  const b = noteRect(n);
  return x >= b.x + b.w - Math.min(EDGE_PX, b.w / 3);
};

function cellAt(row: number, x: number): Cell | null {
  const step = Math.floor(tickOf(x) / props.grid);
  const from = step * props.grid;
  if (row < 0 || from < 0 || from >= props.doc.lengthTicks) return null;
  return { row: rows.value[row], from, to: Math.min(from + props.grid, props.doc.lengthTicks) };
}

function velocityAt(y: number) {
  return Math.round(Math.min(127, Math.max(1, ((velTop.value + VEL - y) / VEL) * 127)));
}

function onPointerDown(e: PointerEvent) {
  if (e.button !== 0) return;
  const { x, y } = local(e);
  const el = canvas.value!;
  if (!keys.value && rowAt(y) >= 0) emit("activate", rows.value[rowAt(y)]);
  if (y < RULER) {
    drag = { kind: "seek" };
    emit("seek", Math.max(0, snapTick(tickOf(x), e)));
  } else if (y >= velTop.value && y < velTop.value + VEL) {
    const n = stemAt(x);
    if (!n) return;
    const ids = props.selection.has(n.id) ? new Set(props.selection) : new Set([n.id]);
    if (!props.selection.has(n.id)) emit("select", ids);
    drag = { kind: "velocity", anchor: n, ids, base: props.doc };
    onPointerMove(e);
  } else if (props.mode === "grid") {
    const r = rowAt(y);
    const cell = cellAt(r, x);
    if (!cell) return;
    const fill = !notesInCell(props.doc, cell).length;
    drag = { kind: "paint", fill, row: r, lastStep: cell.from / props.grid, cells: new Map([[`${cell.row}:${cell.from}`, cell]]), base: props.doc };
    preview.value = paintCells(props.doc, [cell], fill, props.velocity);
  } else {
    const n = noteAt(x, y);
    if (n) {
      heard = keys.value ? semitones(n.pitch) : null;
      const selected = props.selection.has(n.id);
      let ids: Set<number>;
      if (e.shiftKey) {
        ids = new Set(props.selection);
        ids.add(n.id);
      } else {
        ids = selected ? new Set(props.selection) : new Set([n.id]);
      }
      if (!selected || e.shiftKey) emit("select", ids);
      drag = {
        kind: isEdge(n, x) ? "resize" : "move",
        x0: x,
        y0: y,
        anchor: n,
        ids,
        base: props.doc,
        moved: false,
        toggleOff: e.shiftKey && selected,
      };
    } else if (rowAt(y) >= 0) {
      drag = { kind: "marquee", x0: x, y0: y, x1: x, y1: y, keep: e.shiftKey ? new Set(props.selection) : new Set() };
      if (!e.shiftKey && props.selection.size) emit("select", new Set());
    } else return;
  }
  e.preventDefault();
  el.setPointerCapture(e.pointerId);
  schedule();
}

function onPointerMove(e: PointerEvent) {
  const { x, y } = local(e);
  const d = drag;
  if (!d) {
    hover(x, y);
    return;
  }
  if (d.kind === "seek") {
    emit("seek", Math.max(0, snapTick(tickOf(x), e)));
  } else if (d.kind === "paint") {
    // Stay on the row the stroke began on, and fill every step the pointer passed.
    const cell = cellAt(d.row, Math.min(Math.max(0, x), width.value - 1));
    if (!cell) return;
    const step = cell.from / props.grid;
    const lo = Math.min(step, d.lastStep);
    const hi = Math.max(step, d.lastStep);
    for (let s = lo; s <= hi; s++) {
      const from = s * props.grid;
      if (from >= props.doc.lengthTicks) break;
      d.cells.set(`${cell.row}:${from}`, { row: cell.row, from, to: Math.min(from + props.grid, props.doc.lengthTicks) });
    }
    d.lastStep = step;
    preview.value = paintCells(d.base, [...d.cells.values()], d.fill, props.velocity);
  } else if (d.kind === "move" || d.kind === "resize") {
    if (!d.moved && Math.hypot(x - d.x0, y - d.y0) < 3) return;
    d.moved = true;
    preview.value = dragged(d, x, y, e);
  } else if (d.kind === "marquee") {
    d.x1 = x;
    d.y1 = y;
    const t0 = tickOf(Math.min(d.x0, d.x1));
    const t1 = tickOf(Math.max(d.x0, d.x1));
    const r0 = Math.floor((Math.min(d.y0, d.y1) - RULER) / rowH.value);
    const r1 = Math.floor((Math.max(d.y0, d.y1) - RULER) / rowH.value);
    const ids = new Set(d.keep);
    for (const n of props.doc.notes) {
      if (!visible(n)) continue;
      const r = rows.value.indexOf(rowValue(n));
      if (r >= r0 && r <= r1 && n.tick <= t1 && n.tick + Math.max(n.length, 1 / pxPerTick()) >= t0) ids.add(n.id);
    }
    emit("select", ids);
  } else if (d.kind === "velocity") {
    const delta = velocityAt(y) - d.anchor.velocity;
    const changes = new Map<number, Partial<NoteFields>>();
    for (const n of d.base.notes) if (d.ids.has(n.id)) changes.set(n.id, { velocity: n.velocity + delta });
    preview.value = updateNotes(d.base, changes);
  }
  schedule();
}

/** Sound a key as a note is dragged onto it, once per key. */
let heard: number | null = null;
function hear(semis: number) {
  if (semis === heard || props.playing) return;
  heard = semis;
  emit("key", semis);
}

/** The doc with the selection moved or resized (Ctrl: moved copies, originals stay). */
function dragged(d: Extract<Drag, { kind: "move" | "resize" }>, x: number, y: number, e: PointerEvent): PatternDoc {
  const notes = d.base.notes.filter((n) => d.ids.has(n.id));
  const dt = (x - d.x0) / pxPerTick();
  const changes = new Map<number, Partial<NoteFields>>();
  if (d.kind === "resize") {
    const minLen = snapOn(e) ? props.grid : 1;
    const end = snapTick(d.anchor.tick + d.anchor.length + dt, e);
    const delta = Math.max(minLen, end - d.anchor.tick) - d.anchor.length;
    for (const n of notes) changes.set(n.id, { length: Math.max(minLen, n.length + delta) });
    lastLength = d.anchor.length + delta;
    return updateNotes(d.base, changes);
  }
  let delta = snapTick(d.anchor.tick + dt, e) - d.anchor.tick;
  const minTick = Math.min(...notes.map((n) => n.tick));
  const maxTick = Math.max(...notes.map((n) => n.tick));
  delta = Math.min(Math.max(delta, -minTick), d.base.lengthTicks - 1 - maxTick);
  let dr = Math.round((y - d.y0) / rowH.value);
  const rowIx = notes.map((n) => rows.value.indexOf(rowValue(n)));
  if (keys.value) {
    // Every note moves by as many notes of the scale as the one held, so chords stay in it.
    const from = semitones(d.anchor.pitch);
    const target = Math.min(MAX_SEMITONES, Math.max(-MAX_SEMITONES, from - dr));
    let steps = dr ? stepsBetween(props.scale, from, nearest(props.scale, target)) : 0;
    const fits = () => notes.every((n) => stepBy(props.scale, semitones(n.pitch), steps) !== undefined);
    while (steps && !fits()) steps -= Math.sign(steps);
    if (!delta && !steps) return d.base;
    hear(stepBy(props.scale, from, steps)!);
    return place(
      notes.map((n) => ({
        ...(steps ? { pitch: pitchOf(stepBy(props.scale, semitones(n.pitch), steps)!) } : {}),
        tick: n.tick + delta,
      })),
    );
  }
  dr = Math.min(Math.max(dr, -Math.min(...rowIx)), rows.value.length - 1 - Math.max(...rowIx));
  if (!delta && !dr) return d.base;
  return place(notes.map((n, i) => ({ ...fromPadIndex(rows.value[rowIx[i] + dr]), tick: n.tick + delta })));

  function place(moved: Partial<NoteFields>[]): PatternDoc {
    if (e.ctrlKey || e.metaKey) return addNotes(d.base, notes.map((n, i) => ({ ...n, ...moved[i] }))).doc;
    notes.forEach((n, i) => changes.set(n.id, moved[i]));
    return updateNotes(d.base, changes);
  }
}

function onPointerUp(e: PointerEvent) {
  const d = drag;
  drag = null;
  const p = preview.value;
  preview.value = null;
  if (d?.kind === "move" || d?.kind === "resize") {
    if (!d.moved && d.toggleOff) {
      const ids = new Set(props.selection);
      ids.delete(d.anchor.id);
      emit("select", ids);
    } else if (d.moved && p && p !== d.base) {
      // A copy-drag selects the copies, so the next drag moves them on.
      if (e.ctrlKey || e.metaKey) {
        const before = new Set(d.base.notes.map((n) => n.id));
        emit("select", new Set(p.notes.filter((n) => !before.has(n.id)).map((n) => n.id)));
      }
      emit("commit", p);
    }
  } else if (d?.kind === "marquee") {
    // A click that did not drag adds a note; Shift-click keeps the selection as it was.
    if (!e.shiftKey && Math.hypot(d.x1 - d.x0, d.y1 - d.y0) < 3) addAt(d.x0, d.y0, e);
  } else if (p && d && "base" in d && p !== d.base) {
    emit("commit", p);
  }
  const { x, y } = local(e);
  hover(x, y);
  schedule();
}

function hover(x: number, y: number) {
  if (y < RULER) cursor.value = "col-resize";
  else if (y >= velTop.value && y < velTop.value + VEL) cursor.value = stemAt(x) ? "ns-resize" : "";
  else if (props.mode === "grid") cursor.value = rowAt(y) >= 0 ? "pointer" : "";
  else {
    const n = noteAt(x, y);
    cursor.value = n ? (isEdge(n, x) ? "ew-resize" : "grab") : rowAt(y) >= 0 ? "crosshair" : "";
  }
}

/** Add a note where an empty spot of the roll was clicked, and select it. */
function addAt(x: number, y: number, e: { altKey: boolean }) {
  const r = rowAt(y);
  if (r < 0) return;
  const raw = tickOf(x);
  const tick = snapOn(e) ? Math.floor(raw / props.grid) * props.grid : Math.round(raw);
  if (tick < 0 || tick >= props.doc.lengthTicks) return;
  const { doc, ids } = addNotes(props.doc, [
    {
      ...fromPadIndex(keys.value ? props.active! : rows.value[r]),
      ...(keys.value ? { pitch: pitchOf(nearest(props.scale, rows.value[r])) } : {}),
      tick,
      length: lastLength || props.grid,
      velocity: props.velocity,
    },
  ]);
  if (keys.value && !props.playing) emit("key", nearest(props.scale, rows.value[r]));
  emit("commit", doc);
  emit("select", new Set(ids));
}

/** Right-click deletes a note in the roll. */
function onContextMenu(e: MouseEvent) {
  if (props.mode === "grid") return;
  const { x, y } = local(e);
  const hit = noteAt(x, y);
  if (!hit) return;
  e.preventDefault();
  emit("commit", removeNotes(props.doc, props.selection.has(hit.id) ? props.selection : [hit.id]));
}

/** Ctrl + wheel zooms around the pointer; Shift or a sideways scroll moves along. Plain
 * wheel scrolls the page, so a long list of rows can still be scrolled. */
function onWheel(e: WheelEvent) {
  const sideways = e.shiftKey || Math.abs(e.deltaX) > Math.abs(e.deltaY);
  if (e.ctrlKey || e.metaKey) {
    e.preventDefault();
    zoomBy(Math.exp(-e.deltaY * 0.002), local(e).x);
  } else if (sideways && zoomed.value) {
    e.preventDefault();
    const delta = e.shiftKey && !e.deltaX ? e.deltaY : e.deltaX;
    scroll.value += delta / pxPerTick();
    clampScroll();
    schedule();
  }
}

/** Keep the playhead in view while playing, a page at a time. */
function follow(tick: number) {
  if (!zoomed.value) return;
  const span = visibleTicks();
  if (tick < scroll.value || tick > scroll.value + span) {
    scroll.value = tick - span * 0.05;
    clampScroll();
    layerKey = -1;
  }
}

/** Bring a tick into view; used when the cue moves by keyboard. */
function reveal(tick: number) {
  if (zoomed.value && (tick < scroll.value || tick > scroll.value + visibleTicks())) {
    scroll.value = tick - visibleTicks() / 2;
    clampScroll();
    schedule();
  }
}

// ---- Drawing ----

type Colors = Record<
  "wellDeep" | "line" | "lineStrong" | "faint" | "muted" | "accent" | "onAccent" | "teal" | "text" | "mono" | "panel",
  string
>;

function readColors(): Colors {
  const style = getComputedStyle(document.documentElement);
  const v = (name: string) => style.getPropertyValue(name).trim();
  return {
    wellDeep: v("--well-deep"),
    onAccent: v("--on-accent"),
    line: v("--line"),
    lineStrong: v("--line-strong"),
    faint: v("--faint"),
    muted: v("--muted"),
    accent: v("--accent"),
    teal: v("--teal"),
    text: v("--text"),
    mono: v("--mono"),
    panel: v("--panel"),
  };
}

/** Everything but the playhead, drawn again only when something it shows changed. */
const layer = document.createElement("canvas");
/** Bumped by anything the layer shows; -1 forces a redraw. */
let layerVersion = 0;
let layerKey = -1;
let frame = 0;

/** Redraw on the next screen frame; any number of calls before it make one redraw. */
function schedule() {
  layerVersion++;
  if (!frame) frame = requestAnimationFrame(draw);
}

function alpha(velocity: number) {
  return 0.3 + (velocity / 127) * 0.7;
}

/** Fill a rectangle with a theme colour at some opacity, so shades follow the theme. */
function shade(ctx: CanvasRenderingContext2D, color: string, opacity: number, x: number, y: number, w: number, h: number) {
  ctx.globalAlpha = opacity;
  ctx.fillStyle = color;
  ctx.fillRect(x, y, w, h);
  ctx.globalAlpha = 1;
}

/** When the sample runs out after each note of a Legato pad: a note that comes while the
 * pad sounds plays on from where the sample is. */
function legatoEnds(doc: PatternDoc): Map<number, number> {
  const ends = new Map<number, number>();
  /** Per pad: the last note's tick, its speed, and how much of the sample was left then. */
  const last = new Map<number, { tick: number; speed: number; left: number }>();
  for (const n of doc.notes) {
    const ring = props.ring.get(padIndex(n));
    if (!ring?.legato || isPolyNote(n.pitch)) continue;
    const before = last.get(padIndex(n));
    const left = before ? before.left - (n.tick - before.tick) * before.speed : 0;
    const now = { tick: n.tick, speed: 2 ** (semitones(n.pitch) / 12), left: left > 0 ? left : ring.ticks };
    last.set(padIndex(n), now);
    ends.set(n.id, n.tick + now.left / now.speed);
  }
  return ends;
}

/**
 * How long Gate-off pads sound past their notes: up to the end of the sample, the next
 * hit on the pad, or the end of the pattern. A line marks where a sample plays out.
 */
function drawTails(ctx: CanvasRenderingContext2D, doc: PatternDoc, t0: number, t1: number, rowIx: Map<number, number>, c: Colors) {
  const next = new Map<number, number>();
  const legato = legatoEnds(doc);
  for (let i = doc.notes.length - 1; i >= 0; i--) {
    const n = doc.notes[i];
    const pad = padIndex(n);
    const ring = props.ring.get(pad);
    const r = rowIx.get(rowValue(n));
    if (ring === undefined || r === undefined || !visible(n)) continue;
    const cut = (isPolyNote(n.pitch) ? undefined : next.get(pad)) ?? doc.lengthTicks;
    next.set(pad, n.tick);
    const end = Math.min(legato.get(n.id) ?? n.tick + ring.ticks / 2 ** (semitones(n.pitch) / 12), cut);
    if (n.tick > t1 || end < t0) continue;
    const on = props.selection.has(n.id);
    const y = RULER + r * rowH.value + 3;
    const x0 = xOf(Math.min(n.tick + n.length, end));
    const x1 = xOf(end);
    ctx.fillStyle = on ? c.accent : c.teal;
    ctx.globalAlpha = 0.2;
    ctx.fillRect(x0, y, x1 - x0, rowH.value - 6);
    if (end < cut) {
      ctx.globalAlpha = 0.8;
      ctx.fillRect(x1 - 1, y, 1.5, rowH.value - 6);
    }
    ctx.globalAlpha = 1;
  }
}

function drawLayer(ctx: CanvasRenderingContext2D, w: number, h: number, c: Colors) {
  const doc = shown();
  const len = doc.lengthTicks;
  const ppt = pxPerTick();
  const t0 = scroll.value;
  const t1 = t0 + w / ppt;
  const sel = props.selection;
  const rowCount = rows.value.length;
  const rowIx = new Map(rows.value.map((p, i) => [p, i]));

  ctx.fillStyle = c.wellDeep;
  ctx.fillRect(0, 0, w, h);
  // Row stripes, and the lit rows of pads sounding.
  for (let r = 0; r < rowCount; r++) {
    if (keys.value ? !inScale.value.has(rows.value[r]) || (allKeys.value && isBlack(rows.value[r])) : r % 2) {
      // Black dims in any theme, light or dark.
      if (keys.value) shade(ctx, "#000", 0.35, 0, RULER + r * rowH.value, w, rowH.value);
      else shade(ctx, c.text, 0.02, 0, RULER + r * rowH.value, w, rowH.value);
    } else if (keys.value) {
      if (rows.value[r] === 0) shade(ctx, c.teal, 0.1, 0, RULER + r * rowH.value, w, rowH.value - 1);
      else shade(ctx, c.text, 0.03, 0, RULER + r * rowH.value, w, rowH.value - 1);
    }
  }
  // Past the end of the pattern.
  const endX = xOf(len);
  if (endX < w) {
    shade(ctx, "#000", 0.45, endX, 0, w - endX, h);
  }

  // Grid lines: steps, beats, bars.
  const tpb = ticksPerBar(doc);
  const lineAt = (tick: number, color: string, top: number) => {
    const x = Math.round(xOf(tick)) + 0.5;
    ctx.strokeStyle = color;
    ctx.beginPath();
    ctx.moveTo(x, top);
    ctx.lineTo(x, h - BAR_H);
    ctx.stroke();
  };
  ctx.lineWidth = 1;
  const stepPx = props.grid * ppt;
  if (props.mode !== "grid" && stepPx >= 6) {
    for (let t = Math.ceil(t0 / props.grid) * props.grid; t <= Math.min(t1, len); t += props.grid) {
      if (t % PPQ) {
        ctx.globalAlpha = 0.035;
        lineAt(t, c.text, RULER);
        ctx.globalAlpha = 1;
      }
    }
  }
  if (PPQ * ppt >= 4) {
    for (let t = Math.ceil(t0 / PPQ) * PPQ; t <= Math.min(t1, len); t += PPQ) if (t % tpb) lineAt(t, c.line, RULER);
  }
  for (let t = Math.ceil(t0 / tpb) * tpb; t <= Math.min(t1, len); t += tpb) lineAt(t, c.lineStrong, 0);

  // Step grid: a cell per step, filled where a note starts in it.
  if (props.mode === "grid") {
    const filled = new Map<string, PatternNote>();
    for (const n of doc.notes) {
      const key = `${padIndex(n)}:${Math.floor(n.tick / props.grid)}`;
      const prev = filled.get(key);
      if (!prev || sel.has(n.id)) filled.set(key, n);
    }
    const s0 = Math.max(0, Math.floor(t0 / props.grid));
    const s1 = Math.min(Math.ceil(len / props.grid), Math.ceil(t1 / props.grid));
    const gap = stepPx >= 8 ? 2 : stepPx >= 4 ? 1 : 0;
    for (let r = 0; r < rowCount; r++) {
      const y = RULER + r * rowH.value + 3;
      for (let s = s0; s < s1; s++) {
        const x = xOf(s * props.grid);
        const cw = Math.min(stepPx, xOf(len) - x) - gap;
        const n = filled.get(`${rows.value[r]}:${s}`);
        if (n) {
          ctx.globalAlpha = alpha(n.velocity);
          ctx.fillStyle = sel.has(n.id) ? c.accent : c.teal;
        } else {
          // Every other beat a shade lighter, so the steps are easy to count.
          ctx.fillStyle = c.text;
          ctx.globalAlpha = Math.floor((s * props.grid) / PPQ) % 2 ? 0.05 : 0.085;
        }
        ctx.fillRect(x + gap / 2, y, Math.max(1, cw), rowH.value - 6);
        ctx.globalAlpha = 1;
      }
    }
  } else {
    drawTails(ctx, doc, t0, t1, rowIx, c);
    for (const n of doc.notes) {
      if (!visible(n) || n.tick > t1 || n.tick + n.length < t0) continue;
      const r = rowIx.get(rowValue(n));
      if (r === undefined) continue;
      const x = xOf(n.tick);
      const nw = Math.max(3, n.length * ppt);
      const y = RULER + r * rowH.value + 3;
      const on = sel.has(n.id);
      ctx.globalAlpha = alpha(n.velocity);
      ctx.fillStyle = on ? c.accent : c.teal;
      ctx.fillRect(x, y, nw, rowH.value - 6);
      ctx.globalAlpha = 1;
      // A dark notch marks where the note starts.
      shade(ctx, on ? c.onAccent : c.wellDeep, on ? 1 : 0.55, x, y, Math.min(2, nw), rowH.value - 6);
      if (on) {
        ctx.strokeStyle = c.accent;
        ctx.strokeRect(x + 0.5, y + 0.5, nw - 1, rowH.value - 7);
      }
      const semis = semitones(n.pitch);
      if (!keys.value && semis && nw >= 24) {
        ctx.fillStyle = c.wellDeep;
        ctx.font = `10px ${c.mono}`;
        ctx.textBaseline = "middle";
        ctx.fillText(signed(semis), x + 4, y + (rowH.value - 6) / 2 + 0.5);
      }
    }
  }

  // Velocity lane.
  const vt = velTop.value;
  shade(ctx, c.text, 0.025, 0, vt, w, VEL);
  ctx.fillStyle = c.line;
  ctx.fillRect(0, vt - 0.5, w, 1);
  ctx.fillRect(0, vt + VEL / 2, w, 1);
  for (const n of doc.notes) {
    if (!visible(n) || n.tick > t1 || n.tick < t0 - 4 / ppt) continue;
    const x = Math.round(xOf(n.tick));
    const vh = (n.velocity / 127) * (VEL - 4);
    ctx.fillStyle = sel.has(n.id) ? c.accent : c.teal;
    ctx.globalAlpha = sel.size && !sel.has(n.id) ? 0.45 : 1;
    ctx.fillRect(x, vt + VEL - vh, 2, vh);
    ctx.fillRect(x - 2, vt + VEL - vh, 6, 2);
    ctx.globalAlpha = 1;
  }

  // Ruler: bar numbers, and beat numbers when there is room.
  ctx.fillStyle = c.panel;
  ctx.fillRect(0, 0, w, RULER);
  ctx.fillStyle = c.line;
  ctx.fillRect(0, RULER - 1, w, 1);
  ctx.font = `11px ${c.mono}`;
  ctx.textBaseline = "middle";
  const beatPx = PPQ * ppt;
  const barEvery = Math.max(1, Math.ceil(28 / (tpb * ppt)));
  for (let t = Math.floor(t0 / tpb) * tpb; t < Math.min(t1, len); t += tpb) {
    const bar = t / tpb;
    if (bar % barEvery === 0) {
      ctx.fillStyle = c.muted;
      ctx.fillText(String(bar + 1), xOf(t) + 4, RULER / 2);
    }
    if (beatPx >= 34) {
      ctx.fillStyle = c.faint;
      for (let b = 1; b < doc.beatsPerBar; b++) ctx.fillText(`${bar + 1}.${b + 1}`, xOf(t + b * PPQ) + 4, RULER / 2);
    }
  }

  // Marquee.
  if (drag?.kind === "marquee") {
    const x = Math.min(drag.x0, drag.x1);
    const y = Math.min(drag.y0, drag.y1);
    shade(ctx, c.accent, 0.08, x, y, Math.abs(drag.x1 - drag.x0), Math.abs(drag.y1 - drag.y0));
    ctx.strokeStyle = c.accent;
    ctx.strokeRect(x + 0.5, y + 0.5, Math.abs(drag.x1 - drag.x0), Math.abs(drag.y1 - drag.y0));
  }

  // Where the zoomed view sits in the whole pattern.
  if (zoomed.value) {
    shade(ctx, c.text, 0.12, 0, h - 4, w, 4);
    shade(ctx, c.text, 0.6, (t0 / len) * w, h - 4, Math.max(4, ((t1 - t0) / len) * w), 4);
  }
}

function draw() {
  cancelAnimationFrame(frame);
  frame = 0;
  const el = canvas.value;
  if (!el) return;
  const dpr = window.devicePixelRatio || 1;
  const w = width.value;
  const h = height.value;
  const pw = Math.max(1, Math.round(w * dpr));
  const ph = Math.max(1, Math.round(h * dpr));
  const c = readColors();
  const tick = props.playing ? props.position() : props.cue;
  if (props.playing) follow(tick);

  if (layer.width !== pw || layer.height !== ph) {
    layer.width = pw;
    layer.height = ph;
    layerKey = -1;
  }
  if (layerKey !== layerVersion) {
    layerKey = layerVersion;
    const lc = layer.getContext("2d")!;
    lc.setTransform(dpr, 0, 0, dpr, 0, 0);
    drawLayer(lc, w, h, c);
  }

  if (el.width !== pw || el.height !== ph) {
    el.width = pw;
    el.height = ph;
  }
  const ctx = el.getContext("2d")!;
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.drawImage(layer, 0, 0);
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

  // The playhead, or the cue marker where play will start.
  const x = Math.round(xOf(tick)) + 0.5;
  if (x >= 0 && x <= w) {
    ctx.strokeStyle = props.playing ? c.text : c.accent;
    ctx.globalAlpha = props.playing ? 0.9 : 0.7;
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(x, RULER);
    ctx.lineTo(x, h - BAR_H);
    ctx.stroke();
    ctx.globalAlpha = 1;
    ctx.fillStyle = props.playing ? c.text : c.accent;
    ctx.beginPath();
    ctx.moveTo(x - 5, RULER - 8);
    ctx.lineTo(x + 5, RULER - 8);
    ctx.lineTo(x, RULER - 1);
    ctx.closePath();
    ctx.fill();
  }

  if (props.playing) frame = requestAnimationFrame(draw);
}

defineExpose({ zoomBy, fit, zoomed, reveal });

onMounted(() => {
  observer = new ResizeObserver(() => {
    width.value = Math.max(1, wrap.value?.clientWidth ?? 1);
    rollHeight.value = roll.value?.clientHeight ?? 0;
    clampScroll();
    schedule();
  });
  if (wrap.value) observer.observe(wrap.value);
  if (roll.value) observer.observe(roll.value);
  width.value = Math.max(1, wrap.value?.clientWidth ?? 1);
  draw();
});
// A new theme changes the colours the layer was drawn in.
onMounted(() => window.addEventListener(THEME_CHANGED, schedule));
onBeforeUnmount(() => {
  observer?.disconnect();
  cancelAnimationFrame(frame);
  window.removeEventListener(THEME_CHANGED, schedule);
});
watch(
  () => [props.doc, props.mode, props.grid, props.selection, props.velocity, props.ring, props.active, props.scale, height.value],
  () => {
    clampScroll();
    schedule();
  },
);
watch(
  () => [props.playing, props.cue],
  () => {
    // The playhead alone: the layer stays as it is.
    if (!frame) frame = requestAnimationFrame(draw);
  },
);

const sampleName = (row: number) => store.pads[row]?.name ?? "";
</script>

<template>
  <div ref="roll" class="roll" :class="{ fill }">
    <div class="labels">
      <div class="label-ruler" :style="{ height: `${RULER}px` }" />
      <template v-if="keys">
        <div
          v-for="semis in rows"
          :key="`key${semis}`"
          class="key"
          :class="{ black: isBlack(semis), root: semis === 0, off: !inScale.has(semis), lit: lit.has(semis) }"
          :style="{ height: `${rowH}px` }"
          title="Click to hear this key"
          @click="emit('key', semis)"
        >
          <span class="mono">{{ keyName(semis) }}</span>
          <span class="offset mono">{{ semis === 0 ? "original" : signed(semis) }}</span>
        </div>
      </template>
      <template v-else>
      <div
        v-for="row in rows"
        :key="row"
        class="row-label"
        :class="{ lit: lit.has(row), active: active === row }"
        :style="{ height: `${rowH}px` }"
        :title="`${padLabel(row)} ${sampleName(row)} — click to hear it on the SP-404MKII`"
        @click="emit('activate', row), emit('audition', row)"
      >
        <span class="pad mono">{{ padLabel(row) }}</span>
        <span class="name">{{ sampleName(row) }}</span>
        <button class="ghost remove" title="Remove this row and its notes" @click.stop="emit('removeRow', row)">
          <Icon name="close" :size="11" />
        </button>
      </div>
      </template>
      <div class="vel-label label" :style="{ marginTop: `${VEL_GAP}px`, height: `${VEL}px` }">Velocity</div>
    </div>
    <div ref="wrap" class="canvas-wrap">
      <canvas
        ref="canvas"
        :style="{ height: `${height}px`, cursor }"
        @pointerdown="onPointerDown"
        @pointermove="onPointerMove"
        @pointerup="onPointerUp"
        @pointercancel="onPointerUp"
        @contextmenu="onContextMenu"
        @wheel="onWheel"
      />
    </div>
  </div>
</template>

<style scoped>
.roll {
  display: flex;
  border: 1px solid var(--line);
  border-radius: 8px;
  overflow: hidden;
  background: var(--well-deep);
}

.roll.fill {
  flex: 1;
  min-height: 0;
  overflow: hidden auto;
}

.labels {
  flex: none;
  width: 150px;
  border-right: 1px solid var(--line);
  background: var(--panel);
}

.label-ruler {
  border-bottom: 1px solid var(--line);
}

.row-label {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 0 4px 0 8px;
  font-size: 12px;
  cursor: pointer;
  border-left: 3px solid transparent;
}

.row-label:nth-child(odd) {
  background: color-mix(in srgb, var(--text) 2%, transparent);
}

.row-label:hover {
  background: var(--panel-2);
}

.row-label.active {
  background: var(--panel-2);
}

.row-label.active .name {
  color: var(--text);
}

.row-label.lit {
  border-left-color: var(--teal);
  background: var(--teal-soft);
}

/* The keys keep a real keyboard's black and white in every theme. */
.key {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 8px 0 11px;
  font-size: 11px;
  line-height: 1;
  cursor: pointer;
  color: #17181c;
  background: #d9dade;
  border-bottom: 1px solid #a9abb3;
}

.key.black {
  color: #c9cbd3;
  background: linear-gradient(90deg, #24262d 72%, #d9dade 72%);
  border-bottom-color: transparent;
}

.key .offset {
  opacity: 0.6;
}

.key.black .offset {
  color: #17181c;
}

.key.root {
  font-weight: 700;
  box-shadow: inset 4px 0 0 var(--teal);
}

.key.off {
  opacity: 0.35;
}

.key:hover {
  filter: brightness(1.12);
}

.key.lit {
  background: var(--teal);
  color: var(--well-deep);
}

.pad {
  color: var(--teal);
  width: 28px;
  flex: none;
}

.name {
  flex: 1;
  min-width: 0;
  color: var(--muted);
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.remove {
  padding: 3px;
  visibility: hidden;
}

.row-label:hover .remove {
  visibility: visible;
}

.vel-label {
  display: flex;
  align-items: center;
  padding-left: 11px;
  border-top: 1px solid var(--line);
}

.canvas-wrap {
  flex: 1;
  min-width: 0;
}

canvas {
  width: 100%;
  display: block;
  touch-action: none;
}
</style>
