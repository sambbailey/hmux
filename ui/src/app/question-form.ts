import { Signal, computed, signal } from '@angular/core';
import { QuestionContent, QuestionField } from './api.service';

/** What the owner has filled in on a question, whatever draws it (the chat's card, the iPhone's screen). */
export class QuestionForm {
  private readonly values = signal<QuestionContent>({});

  constructor(private readonly fields: Signal<QuestionField[]>) {}

  /** The questions: each field, with an "Other" box joined to the question above it. */
  readonly groups = computed(() => {
    const out: QuestionField[][] = [];
    for (const f of this.fields()) {
      if (this.isOther(f) && out.length) out[out.length - 1].push(f);
      else out.push([f]);
    }
    return out;
  });

  /** The adapter's optional free-text box under a question: shown as one compact input. */
  isOther(f: QuestionField): boolean {
    return f.kind === 'text' && f.title === 'Other';
  }

  value(key: string): string | string[] | undefined {
    return this.values()[key];
  }

  text(key: string): string {
    const v = this.value(key);
    return typeof v === 'string' ? v : '';
  }

  isPicked(f: QuestionField, value: string): boolean {
    const v = this.value(f.key);
    return Array.isArray(v) ? v.includes(value) : v === value;
  }

  toggle(f: QuestionField, value: string): void {
    this.values.update((all) => {
      if (f.kind !== 'multi') return { ...all, [f.key]: value };
      const cur = Array.isArray(all[f.key]) ? (all[f.key] as string[]) : [];
      return { ...all, [f.key]: cur.includes(value) ? cur.filter((x) => x !== value) : [...cur, value] };
    });
  }

  setText(key: string, value: string): void {
    this.values.update((all) => ({ ...all, [key]: value }));
  }

  answered(group: QuestionField[]): boolean {
    return group.some((f) => filled(this.value(f.key)));
  }

  /** The filled fields only. */
  content(): QuestionContent {
    return Object.fromEntries(Object.entries(this.values()).filter(([, v]) => filled(v)));
  }

  reset(): void {
    this.values.set({});
  }
}

function filled(v: string | string[] | undefined): boolean {
  return Array.isArray(v) ? v.length > 0 : !!v?.trim();
}
