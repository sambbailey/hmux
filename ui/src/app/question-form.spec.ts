import { signal } from '@angular/core';
import { QuestionField } from './api.service';
import { QuestionForm } from './question-form';

const opts = (...v: string[]) => v.map((value) => ({ value, title: value }));
const day: QuestionField = { key: 'day', kind: 'single', title: 'Day', options: opts('Mon', 'Sun') };
const dayOther: QuestionField = { key: 'day_other', kind: 'text', title: 'Other' };
const who: QuestionField = { key: 'who', kind: 'multi', title: 'Who', options: opts('A', 'B') };

const form = () => new QuestionForm(signal([day, dayOther, who]));

describe('QuestionForm', () => {
  it('joins an Other box to the question above it', () => {
    const f = form();
    expect(f.groups()).toEqual([[day, dayOther], [who]]);
    expect(f.isOther(dayOther)).toBe(true);
    expect(f.isOther(day)).toBe(false);
  });

  it('replaces a single pick, and adds and removes multi picks', () => {
    const f = form();
    f.toggle(day, 'Mon');
    f.toggle(day, 'Sun');
    f.toggle(who, 'A');
    f.toggle(who, 'B');
    f.toggle(who, 'A');
    expect(f.isPicked(day, 'Mon')).toBe(false);
    expect(f.isPicked(who, 'B')).toBe(true);
    expect(f.content()).toEqual({ day: 'Sun', who: ['B'] });
  });

  it('leaves out what is empty', () => {
    const f = form();
    f.setText('day_other', '  ');
    f.toggle(who, 'A');
    f.toggle(who, 'A');
    expect(f.content()).toEqual({});
    expect(f.answered([day, dayOther])).toBe(false);
    f.setText('day_other', 'Tue');
    expect(f.answered([day, dayOther])).toBe(true);
    expect(f.text('day_other')).toBe('Tue');
  });

  it('starts over on reset', () => {
    const f = form();
    f.toggle(day, 'Mon');
    f.reset();
    expect(f.content()).toEqual({});
  });
});
