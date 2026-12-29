import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi, StopDto } from '../api.service';
import { PaneClipboard } from '../clipboard';
import { StopsViewComponent } from './stops-view.component';

const NOW = new Date(2026, 11, 29, 14, 0).getTime();

function stop(id: number, over: Partial<StopDto> = {}): StopDto {
  return {
    id, projectId: 'w1', ticketId: id, title: `Ticket ${id}`, deleted: false, runId: 1, kind: 'question', level: null,
    reason: `reason ${id}`, tries: 1, agentId: `a${id}`, chatMark: '7', openedMs: NOW - 60_000, closedMs: NOW - 30_000,
    endedBy: 'owner', outcome: 'left', ...over,
  };
}

const STOPS = [
  stop(1, { closedMs: null, endedBy: null, outcome: null, openedMs: NOW - 2 * 3600_000, level: 10 }),
  stop(2, { kind: 'checks', endedBy: 'hmux', outcome: 'resumed' }),
  stop(3, { kind: 'stopped', endedBy: 'agent', outcome: 'submitted', deleted: true }),
];

function mount(stops = STOPS, over: { agents?: string[]; report?: string } = {}) {
  const written: string[] = [];
  const api = { ticketDebugReport: vi.fn(async () => over.report ?? 'the report') };
  TestBed.resetTestingModule();
  TestBed.configureTestingModule({
    providers: [
      { provide: HmuxApi, useValue: api },
      { provide: PaneClipboard, useValue: { writeText: async (t: string) => void written.push(t) } },
    ],
  });
  const fixture = TestBed.createComponent(StopsViewComponent);
  fixture.componentRef.setInput('workspaceId', 'w1');
  fixture.componentRef.setInput('stops', stops);
  fixture.componentRef.setInput('agentIds', new Set(over.agents ?? ['a1', 'a2']));
  fixture.componentRef.setInput('now', NOW);
  fixture.detectChanges();
  const el = fixture.nativeElement as HTMLElement;
  const rows = () => [...el.querySelectorAll<HTMLElement>('.row')];
  const row = (id: number) => el.querySelector<HTMLElement>(`.row[data-id="${id}"]`)!;
  const button = (scope: HTMLElement, label: string) =>
    [...scope.querySelectorAll<HTMLButtonElement>('button')].find((b) => b.textContent!.trim() === label);
  const text = (e: Element) => e.textContent!.replace(/\s+/g, ' ').trim();
  return { fixture, el, rows, row, button, text, api, written };
}

describe('StopsViewComponent', () => {
  beforeEach(() => localStorage.clear());

  it('open stops come first with a running duration; closed ones say who settled them and how', () => {
    const { el, rows, row, text, fixture } = mount();
    expect(rows().map((r) => r.dataset['id'])).toEqual(['1', '2', '3']);
    expect([...el.querySelectorAll('h3')].map(text)).toEqual(['Stopped now', 'Earlier · today']);
    expect(text(row(1))).toContain('waiting for you');
    expect(text(row(1))).toContain('L10');
    expect(text(row(1).querySelector('.dur')!)).toBe('2h 0m');
    fixture.componentRef.setInput('now', NOW + 60_000);
    fixture.detectChanges();
    expect(text(row(1).querySelector('.dur')!)).toBe('2h 1m');
    expect(text(row(2))).toContain('hmux · resumed');
    expect(text(row(2).querySelector('.dur')!)).toBe('30s');
  });

  it('the kind filter hides the rest', () => {
    const { el, rows, button, fixture } = mount();
    button(el.querySelector<HTMLElement>('.filters')!, 'Checks 1')!.click();
    fixture.detectChanges();
    expect(rows().map((r) => r.dataset['id'])).toEqual(['2']);
    button(el.querySelector<HTMLElement>('.filters')!, 'All 3')!.click();
    fixture.detectChanges();
    expect(rows().length).toBe(3);
  });

  it('marks what is new since the last visit, per workspace', () => {
    localStorage.setItem('hmux.board.stopsSeen.w1', String(NOW - 90_000));
    const first = mount();
    expect(first.row(2).querySelector('.new')).not.toBeNull();
    expect(first.row(1).querySelector('.new')).toBeNull();
    const second = mount();
    expect(second.el.querySelector('.new')).toBeNull();
  });

  it('Open chat names the tab and the place in it, only while the tab is there', () => {
    const { row, button, fixture } = mount();
    const opened: unknown[] = [];
    fixture.componentInstance.openChat.subscribe((e) => opened.push(e));
    button(row(2), 'Open chat')!.click();
    expect(opened).toEqual([{ agentId: 'a2', mark: 7 }]);
    expect(button(row(3), 'Open chat')).toBeUndefined();
  });

  it('a deleted ticket shows its title and "deleted", and its report can be copied', async () => {
    const { row, button, text, fixture, api, written } = mount();
    expect(text(row(3))).toContain('Ticket 3 (deleted)');
    button(row(3), 'Copy report')!.click();
    await fixture.whenStable();
    expect(api.ticketDebugReport).toHaveBeenCalledWith('w1', 3);
    expect(written).toEqual(['the report']);
  });

  it('says so when nothing has stopped', () => {
    const { el, text } = mount([]);
    expect(text(el)).toContain('Nothing has stopped yet.');
  });
});
