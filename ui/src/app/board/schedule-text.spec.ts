import { TriggerDto, TriggerLastDto } from '../api.service';
import { resultText, scheduleText, whenText } from './schedule-text';

const at = (month: number, day: number, hour: number, minute = 0) => Date.UTC(2026, month - 1, day, hour, minute);
/** Sunday 27 December 2026, 12:00 UTC. */
const NOW = at(12, 27, 12);

const trigger = (last: Partial<TriggerLastDto> | null): TriggerDto => ({
  id: 1, name: 'Nightly QA', schedule: { every: 'hours', n: 1 }, description: '', acceptance: '', enabled: true, nextRunMs: null, skippedMs: null,
  last: last && { ticketId: 93, label: 'T-93', result: 'running', ms: NOW, reason: null, ...last },
});

describe('scheduleText', () => {
  const days = (d: number[]) => scheduleText({ every: 'days', days: d, at: '06:00' });

  it('words hourly schedules', () => {
    expect(scheduleText({ every: 'hours', n: 1 })).toBe('Every hour');
    expect(scheduleText({ every: 'hours', n: 6 })).toBe('Every 6 hours');
  });

  it('words day schedules', () => {
    expect(scheduleText({ every: 'days', days: [1, 2, 3, 4, 5, 6, 7], at: '02:00' })).toBe('Every day at 02:00');
    expect(days([1, 2, 3, 4, 5])).toBe('Weekdays at 06:00');
    expect(days([1])).toBe('Mondays at 06:00');
    expect(days([4, 1])).toBe('Mon, Thu at 06:00');
  });
});

describe('whenText', () => {
  it('counts today, tomorrow, the week and later as calendar days', () => {
    expect(whenText(at(12, 27, 14), NOW, 'UTC')).toBe('Today 14:00');
    expect(whenText(at(12, 28, 2), NOW, 'UTC')).toBe('Tomorrow 02:00');
    expect(whenText(at(12, 28, 23, 30), NOW, 'UTC')).toBe('Tomorrow 23:30');
    expect(whenText(at(12, 29, 0, 0), NOW, 'UTC')).toBe('Tue 00:00');
    expect(whenText(Date.UTC(2027, 0, 2, 6), NOW, 'UTC')).toBe('Sat 06:00');
    expect(whenText(Date.UTC(2027, 0, 3, 6), NOW, 'UTC')).toBe('3 Jan 06:00');
    expect(whenText(Date.UTC(2027, 0, 12, 6), NOW, 'UTC')).toBe('12 Jan 06:00');
  });

  it('counts the days in the given zone', () => {
    // 23:30 UTC on the 27th is already the 28th in Tokyo, as is "now" at 16:00 UTC.
    expect(whenText(at(12, 27, 23, 30), NOW, 'Asia/Tokyo')).toBe('Tomorrow 08:30');
    expect(whenText(at(12, 27, 23, 30), at(12, 27, 16), 'Asia/Tokyo')).toBe('Today 08:30');
  });

  it('counts calendar days across a daylight-saving change', () => {
    // Europe/London moves its clocks forward at 01:00 UTC on 28 March 2027.
    const london = (ms: number, now: number) => whenText(ms, now, 'Europe/London');
    expect(london(Date.UTC(2027, 2, 28, 1), Date.UTC(2027, 2, 27, 12))).toBe('Tomorrow 02:00');
    // 23:30 BST on the 28th: an hour later is already the 29th.
    expect(london(Date.UTC(2027, 2, 28, 23, 30), Date.UTC(2027, 2, 28, 22, 30))).toBe('Tomorrow 00:30');
    expect(london(Date.UTC(2027, 3, 1, 5), Date.UTC(2027, 2, 27, 12))).toBe('Thu 06:00');
  });

  it('uses the local zone when the host gives none', () => {
    const local = new Date(2026, 11, 27, 14, 5).getTime();
    expect(whenText(local, new Date(2026, 11, 27, 9).getTime(), null)).toBe('Today 14:05');
  });
});

describe('resultText', () => {
  const text = (last: Partial<TriggerLastDto>) => resultText(trigger(last), NOW, 'UTC');

  it('is null when it never ran', () => {
    expect(resultText(trigger(null), NOW, 'UTC')).toBeNull();
  });

  it('dates what finished', () => {
    expect(text({ result: 'nothing_to_do', ms: at(12, 27, 2, 14) })).toEqual({ text: 'Nothing to do · today 02:14', needsYou: false });
    expect(text({ result: 'merged', label: 'T-88', ms: at(12, 20, 3) })).toEqual({ text: 'T-88 merged · 20 Dec', needsYou: false });
  });

  it('only a ticket that needs you is flagged', () => {
    expect(text({ result: 'needs_you' })).toEqual({ text: 'T-93 needs you, so the next run waits', needsYou: true });
    expect(text({ result: 'running' })).toEqual({ text: 'T-93 running', needsYou: false });
    expect(text({ result: 'review' })).toEqual({ text: 'T-93 in review', needsYou: false });
    expect(text({ result: 'waiting' })).toEqual({ text: 'T-93 waiting in Backlog', needsYou: false });
  });

  it('flags a review that is yours, and a merge that failed', () => {
    expect(text({ result: 'your_review' })).toEqual({ text: 'T-93 waits for your review, so the next run waits', needsYou: true });
    expect(text({ result: 'merge_failed' })).toEqual({ text: 'T-93 didn’t merge, so the next run waits', needsYou: true });
  });

  it('says when a run was skipped behind a ticket that is not flagged', () => {
    const skipped = (result: TriggerLastDto['result'], skippedMs = at(12, 27, 2)) =>
      resultText({ ...trigger({ result }), skippedMs }, NOW, 'UTC')!.text;
    expect(skipped('running')).toBe('T-93 running · skipped today 02:00');
    expect(skipped('review')).toBe('T-93 in review · skipped today 02:00');
    expect(skipped('waiting')).toBe('T-93 waiting in Backlog · skipped today 02:00');
    expect(skipped('running', at(12, 20, 2))).toBe('T-93 running · skipped 20 Dec');
    expect(skipped('needs_you')).toBe('T-93 needs you, so the next run waits');
    expect(skipped('merged')).toBe('T-93 merged · today 12:00');
  });
});
