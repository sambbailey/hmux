import { OptionChoice } from './option-picker.component';

/** The footer pickers of a Claude tab, by the adapter's config category. */
export type PickerCategory = 'model' | 'thought_level' | 'mode';

/** The modes ⇧Tab steps through, in order. Auto and Bypass permissions need a deliberate pick. */
export const MODE_CYCLE = ['default', 'acceptEdits', 'plan'] as const;

/**
 * The value a keyboard cycle moves to from `current`, or null when there is
 * nothing to move to. Mode: the next offered entry of {@link MODE_CYCLE}
 * (the first offered one when `current` is outside the cycle). Others: the
 * next offered choice, wrapping.
 */
export function nextChoice(category: PickerCategory, choices: OptionChoice[], current: string): string | null {
  const values =
    category === 'mode' ? MODE_CYCLE.filter((m) => choices.some((c) => c.value === m)) : choices.map((c) => c.value);
  if (!values.length) return null;
  const i = values.indexOf(current);
  const next = values[(i + 1) % values.length];
  return next === current ? null : next;
}
