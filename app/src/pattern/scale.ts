// Scales for the piano roll: those of the unit's chromatic mode, in its order. Pitches are
// semitones from the sample's own pitch, which counts as C.
import { MAX_SEMITONES } from "./model";

export const SCALES = [
  { id: "chromatic", name: "Chromatic", steps: [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11] },
  { id: "major", name: "Major", steps: [0, 2, 4, 5, 7, 9, 11] },
  { id: "minor", name: "Minor", steps: [0, 2, 3, 5, 7, 8, 10] },
  { id: "dorian", name: "Dorian", steps: [0, 2, 3, 5, 7, 9, 10] },
  { id: "phrygian", name: "Phrygian", steps: [0, 1, 3, 5, 7, 8, 10] },
  { id: "major-penta", name: "Major pentatonic", steps: [0, 2, 4, 7, 9] },
  { id: "minor-penta", name: "Minor pentatonic", steps: [0, 3, 5, 7, 10] },
] as const;

export const NOTE_NAMES = ["C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B"];
export const pitchClass = (semis: number) => ((semis % 12) + 12) % 12;

/** The pitches of a scale within the unit's range, lowest first. */
export function scalePitches(id: string, root: number): number[] {
  const steps: readonly number[] = (SCALES.find((s) => s.id === id) ?? SCALES[0]).steps;
  const all = Array.from({ length: 2 * MAX_SEMITONES + 1 }, (_, i) => i - MAX_SEMITONES);
  return all.filter((s) => steps.includes(pitchClass(s - root)));
}

/** The pitch of the scale closest to `semis`; the lower one of two as close. */
export const nearest = (scale: readonly number[], semis: number) =>
  scale.reduce((best, s) => (Math.abs(s - semis) < Math.abs(best - semis) ? s : best));

/** How many notes of the scale it takes to get from one pitch to another, down negative. */
export const stepsBetween = (scale: readonly number[], from: number, to: number) =>
  to >= from ? scale.filter((s) => s > from && s <= to).length : -scale.filter((s) => s < from && s >= to).length;

/** The pitch `steps` notes of the scale away, or undefined past the unit's range. A pitch
 * outside the scale moves onto it with the first step. */
export function stepBy(scale: readonly number[], from: number, steps: number): number | undefined {
  if (!steps) return from;
  if (steps > 0) return scale.filter((s) => s > from)[steps - 1];
  const below = scale.filter((s) => s < from);
  return below[below.length + steps];
}
