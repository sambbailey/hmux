import type { ScheduleDto, TriggerDto, TriggerLastDto } from '../api.service';

export type { ScheduleDto };

/** 1 = Monday, as the backend counts them. */
const DAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
const LONG_DAYS = ['Mondays', 'Tuesdays', 'Wednesdays', 'Thursdays', 'Fridays', 'Saturdays', 'Sundays'];
const MONTHS = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];

export function scheduleText(s: ScheduleDto): string {
  if (s.every === 'hours') return s.n === 1 ? 'Every hour' : `Every ${s.n} hours`;
  const days = [...s.days].sort((a, b) => a - b);
  const which =
    days.length === 7 ? 'Every day'
    : days.join() === '1,2,3,4,5' ? 'Weekdays'
    : days.length === 1 ? LONG_DAYS[days[0] - 1]
    : days.map((d) => DAYS[d - 1]).join(', ');
  return `${which} at ${s.at}`;
}

/** A moment as the host's clock shows it; `day` numbers calendar days, so two of them subtract. */
function wall(ms: number, timeZone: string | null): { day: number; date: string; time: string } {
  const parts = new Intl.DateTimeFormat('en-GB', {
    timeZone: timeZone ?? undefined, year: 'numeric', month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit', hourCycle: 'h23',
  }).formatToParts(ms);
  const get = (type: Intl.DateTimeFormatPartTypes) => parts.find((p) => p.type === type)!.value;
  return {
    day: Date.UTC(Number(get('year')), Number(get('month')) - 1, Number(get('day'))) / 86_400_000,
    date: `${Number(get('day'))} ${MONTHS[Number(get('month')) - 1]}`,
    time: `${get('hour')}:${get('minute')}`,
  };
}

/** When a schedule next runs: `Today 14:00`, `Tomorrow 02:00`, `Mon 06:00`, `12 Jan 06:00`. */
export function whenText(ms: number, now: number, timeZone: string | null): string {
  const then = wall(ms, timeZone);
  const ahead = then.day - wall(now, timeZone).day;
  if (ahead === 0) return `Today ${then.time}`;
  if (ahead === 1) return `Tomorrow ${then.time}`;
  // Day 0 of the epoch was a Thursday.
  if (ahead > 1 && ahead < 7) return `${DAYS[(then.day + 3) % 7]} ${then.time}`;
  return `${then.date} ${then.time}`;
}

/** A last ticket that waits on the user, so the next run waits too. */
export function needsYou(result: TriggerLastDto['result']): boolean {
  return result === 'needs_you' || result === 'your_review' || result === 'merge_failed';
}

/** What a schedule's last ticket came to; null when it never ran. */
export function resultText(t: TriggerDto, now: number, timeZone: string | null): { text: string; needsYou: boolean } | null {
  const last = t.last;
  if (!last) return null;
  const past = (ms = last.ms) => {
    const then = wall(ms, timeZone);
    return then.day === wall(now, timeZone).day ? `today ${then.time}` : then.date;
  };
  const text = {
    nothing_to_do: () => `Nothing to do · ${past()}`,
    merged: () => `${last.label} merged · ${past()}`,
    needs_you: () => `${last.label} needs you, so the next run waits`,
    running: () => `${last.label} running`,
    review: () => `${last.label} in review`,
    waiting: () => `${last.label} waiting in Backlog`,
    your_review: () => `${last.label} waits for your review, so the next run waits`,
    merge_failed: () => `${last.label} didn’t merge, so the next run waits`,
  }[last.result]();
  // A ticket that waits on the user says so already.
  const skipped = t.skippedMs && ['running', 'review', 'waiting'].includes(last.result) ? ` · skipped ${past(t.skippedMs)}` : '';
  return { text: text + skipped, needsYou: needsYou(last.result) };
}
