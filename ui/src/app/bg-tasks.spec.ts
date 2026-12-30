import { Component, signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { BgTaskDto, ChatBlock, HmuxApi } from './api.service';
import { BgTaskPanelComponent, plainOutput } from './bg-task-panel.component';
import { BgTaskRowComponent } from './bg-task-row.component';
import { BgTasksMenuComponent } from './bg-tasks-menu.component';
import { BgTasks, KEEP_ENDED_MS, bgElapsed, bgEndWord, bgEnds, bgLabel, bgMenuList, bgRunning } from './bg-tasks';
import { TranscriptBlocksComponent } from './transcript-blocks.component';
import { buildView } from './transcript-view';

const task = (over: Partial<BgTaskDto> = {}): BgTaskDto => ({
  id: 'k1',
  toolCallId: 't1',
  command: 'npm run dev',
  description: null,
  outputPath: '/private/tmp/x/tasks/k1.output',
  state: 'running',
  startedMs: 0,
  endedMs: null,
  exitCode: null,
  endAt: null,
  stopping: false,
  ...over,
});

async function flush(f: { detectChanges(): void; whenStable(): Promise<unknown> }) {
  for (let i = 0; i < 3; i++) {
    await Promise.resolve();
    f.detectChanges();
    await f.whenStable();
  }
}

function api(over: Record<string, unknown> = {}) {
  let onBg: (e: { agentId: string }) => void = () => {};
  const a = {
    acpBgTasks: vi.fn().mockResolvedValue([]),
    acpBgTaskStop: vi.fn().mockResolvedValue(undefined),
    acpBgTaskOutput: vi.fn().mockResolvedValue({ text: '', offset: 0, skipped: false }),
    onAcpBgTasks: vi.fn((cb: (e: { agentId: string }) => void) => ((onBg = cb), Promise.resolve(() => {}))),
    ...over,
  };
  return { a, fire: (agentId: string) => onBg({ agentId }) };
}

describe('background task helpers', () => {
  it('names a task by its command, clipped', () => {
    expect(bgLabel(task())).toBe('npm run dev');
    expect(bgLabel(task({ command: 'cargo test \\\n  --workspace' }))).toBe('cargo test \\');
    const long = bgLabel(task({ command: 'x'.repeat(100) }));
    expect(long).toHaveLength(60);
    expect(long.endsWith('…')).toBe(true);
    expect(bgLabel(task({ command: '  ', description: 'Dev server' }))).toBe('Dev server');
  });

  it('counts running tasks and formats elapsed time', () => {
    expect(bgRunning([task(), task({ id: 'k2', state: 'done' })])).toBe(1);
    expect(bgElapsed(task({ startedMs: 0 }), 134_000)).toBe('2:14');
    expect(bgElapsed(task({ startedMs: 0, endedMs: 3_725_000, state: 'done' }), 9e9)).toBe('1:02:05');
    expect(bgEndWord(task({ state: 'stopped' }))).toBe('stopped by you');
    expect(bgEndWord(task({ state: 'done' }))).toBe('finished');
    expect(bgEndWord(task({ state: 'failed', exitCode: 2 }))).toBe('failed · exit 2');
    expect(bgEndWord(task({ stopping: true }))).toBe('stopping…');
  });

  it('lists running first, then recently ended, newest first; old ones drop off', () => {
    const now = KEEP_ENDED_MS + 100;
    const list = bgMenuList(
      [
        task({ id: 'old', state: 'done', endedMs: 50 }),
        task({ id: 'a', state: 'done', endedMs: now - 10 }),
        task({ id: 'run' }),
        task({ id: 'b', state: 'stopped', endedMs: now - 5 }),
      ],
      now,
    );
    expect(list.map((t) => t.id)).toEqual(['run', 'b', 'a']);
  });

  it('places end rows before the block they ended at, and past the end last', () => {
    const blocks: ChatBlock[] = [
      { kind: 'text', text: 'one' },
      { kind: 'tool_use', id: 't1', name: 'Bash', arg: 'ls', ts_ms: null },
      { kind: 'text', text: 'two' },
    ];
    const ends = bgEnds([task({ id: 'x', state: 'done', endAt: 2 }), task({ id: 'y', state: 'stopped', endAt: 9 }), task({ id: 'r', endAt: 1 })]);
    expect(buildView(blocks, ends).map((i) => (i.type === 'bg_end' ? `end:${i.taskId}` : i.type))).toEqual(['text', 'group', 'end:x', 'text', 'end:y']);
    expect(buildView(blocks).some((i) => i.type === 'bg_end')).toBe(false);
  });

  it('strips terminal escapes from output', () => {
    expect(plainOutput('\x1b[32mok\x1b[0m done\r\nnext')).toBe('ok done\r\nnext');
    expect(plainOutput('50%\r100%')).toBe('50%100%');
  });
});

describe('BgTasks store', () => {
  it('fetches on an acp-bg-tasks event and counts running tasks', async () => {
    const t = api({ acpBgTasks: vi.fn().mockResolvedValue([task(), task({ id: 'k2', state: 'done' })]) });
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: t.a }] });
    const s = TestBed.inject(BgTasks);
    await Promise.resolve();
    t.fire('a1');
    await vi.waitFor(() => expect(s.running('a1')).toBe(1));
    expect(t.a.acpBgTasks).toHaveBeenCalledWith('a1');
    expect(s.task('a1', 'k2')?.state).toBe('done');
    s.open.set({ agentId: 'a1', taskId: 'k1' });
    s.forget('a1');
    expect(s.tasks('a1')).toEqual([]);
    expect(s.open()).toBeNull();
  });

  it('stops a task and refreshes', async () => {
    const t = api();
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: t.a }] });
    const s = TestBed.inject(BgTasks);
    await s.stop('a1', 'k1');
    expect(t.a.acpBgTaskStop).toHaveBeenCalledWith('a1', 'k1');
    expect(t.a.acpBgTasks).toHaveBeenCalledWith('a1');
  });

  it('stays empty with an API that has no background tasks', async () => {
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: {} }] });
    const s = TestBed.inject(BgTasks);
    await s.refresh('a1');
    expect(s.tasks('a1')).toEqual([]);
  });
});

@Component({
  imports: [BgTaskRowComponent],
  template: `<hmx-bg-task-row [task]="t()" [mode]="mode()" [now]="134000" (opened)="opened = opened + 1" (stopped)="stopped = stopped + 1" />`,
})
class RowHost {
  t = signal(task());
  mode = signal<'start' | 'end'>('start');
  opened = 0;
  stopped = 0;
}

describe('BgTaskRowComponent', () => {
  it('a running start row shows elapsed time, open and stop', async () => {
    const f = TestBed.createComponent(RowHost);
    await flush(f);
    const el = f.nativeElement as HTMLElement;
    expect(el.textContent).toContain('Running in background');
    expect(el.textContent).toContain('2:14');
    const [open, stop] = Array.from(el.querySelectorAll('button'));
    open.click();
    stop.click();
    expect(f.componentInstance.opened).toBe(1);
    expect(f.componentInstance.stopped).toBe(1);
  });

  it('an end row names the command and how it ended, with only "output"', async () => {
    const f = TestBed.createComponent(RowHost);
    f.componentInstance.t.set(task({ state: 'stopped', endedMs: 60_000, endAt: 3 }));
    f.componentInstance.mode.set('end');
    await flush(f);
    const el = f.nativeElement as HTMLElement;
    expect(el.textContent).toContain('npm run dev');
    expect(el.textContent).toContain('stopped by you · 1:00');
    expect(Array.from(el.querySelectorAll('button')).map((b) => b.textContent)).toEqual(['output']);
  });
});

@Component({
  imports: [TranscriptBlocksComponent],
  template: `<hmx-transcript-blocks [items]="items" [bg]="bg" [now]="5000" (bgOpen)="opened.push($event)" (bgStop)="stopped.push($event)" />`,
})
class BlocksHost {
  bg = [task(), task({ id: 'k0', toolCallId: 'old', state: 'done', endedMs: 2000, endAt: 0 })];
  items = buildView(
    [
      { kind: 'tool_use', id: 't1', name: 'Bash', arg: 'npm run dev', ts_ms: null },
      { kind: 'tool_result', tool_use_id: 't1', is_error: false, summary: 'Command running in background with ID: k1', text: '', ts_ms: null },
    ],
    bgEnds(this.bg),
  );
  opened: string[] = [];
  stopped: string[] = [];
}

describe('background tasks in the transcript', () => {
  it('replaces the Bash result line with the task row, and draws end rows', async () => {
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: {} }] });
    const f = TestBed.createComponent(BlocksHost);
    await flush(f);
    const el = f.nativeElement as HTMLElement;
    (el.querySelector('.group-head') as HTMLElement).click();
    await flush(f);
    const rows = Array.from(el.querySelectorAll('hmx-bg-task-row'));
    expect(rows.map((r) => r.className)).toEqual(['end', 'start']);
    expect(el.textContent).not.toContain('Command running in background with ID');
    const stop = Array.from(rows[1].querySelectorAll('button')).find((b) => b.textContent === 'stop')!;
    stop.click();
    (rows[0].querySelector('button') as HTMLElement).click();
    expect(f.componentInstance.stopped).toEqual(['k1']);
    expect(f.componentInstance.opened).toEqual(['k0']);
  });
});

@Component({ imports: [BgTasksMenuComponent], template: `<hmx-bg-tasks-menu agentId="a1" />` })
class MenuHost {}

describe('BgTasksMenuComponent', () => {
  it('is hidden with no tasks', async () => {
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api().a }] });
    const f = TestBed.createComponent(MenuHost);
    await flush(f);
    expect((f.nativeElement as HTMLElement).querySelector('button')).toBeNull();
  });

  it('says how many finished once nothing runs', async () => {
    const t = api({ acpBgTasks: vi.fn().mockResolvedValue([task({ state: 'done', endedMs: Date.now() })]) });
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: t.a }] });
    await TestBed.inject(BgTasks).refresh('a1');
    const f = TestBed.createComponent(MenuHost);
    await flush(f);
    const pill = (f.nativeElement as HTMLElement).querySelector('button')!;
    expect(pill.textContent).toContain('1 finished');
    expect(pill.textContent).not.toContain('background');
  });

  it('shows the running count and opens a picked task', async () => {
    const t = api({ acpBgTasks: vi.fn().mockResolvedValue([task(), task({ id: 'k2', command: 'cargo test' })]) });
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: t.a }] });
    const s = TestBed.inject(BgTasks);
    await s.refresh('a1');
    const f = TestBed.createComponent(MenuHost);
    await flush(f);
    const el = f.nativeElement as HTMLElement;
    const pill = el.querySelector('button')!;
    expect(pill.textContent).toContain('2 in background');
    pill.click();
    await flush(f);
    const items = Array.from(el.querySelectorAll('li'));
    expect(items.map((i) => i.querySelector('.name')?.textContent)).toEqual(['npm run dev', 'cargo test']);
    items[1].click();
    await flush(f);
    expect(s.open()).toEqual({ agentId: 'a1', taskId: 'k2' });
    expect(el.querySelector('li')).toBeNull();
  });
});

@Component({
  imports: [BgTaskPanelComponent],
  template: `<hmx-bg-task-panel agentId="a1" [task]="t()" (closed)="closed = closed + 1" />`,
})
class PanelHost {
  t = signal(task());
  closed = 0;
}

describe('BgTaskPanelComponent', () => {
  afterEach(() => vi.useRealTimers());

  it('shows the command and appends output as it grows', async () => {
    vi.useFakeTimers();
    const out = vi
      .fn()
      .mockResolvedValueOnce({ text: 'ready\n', offset: 6, skipped: false })
      .mockResolvedValueOnce({ text: '\x1b[33mwarn\x1b[0m\n', offset: 20, skipped: false })
      .mockResolvedValue({ text: '', offset: 20, skipped: false });
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api({ acpBgTaskOutput: out }).a }] });
    const f = TestBed.createComponent(PanelHost);
    await flush(f);
    const el = f.nativeElement as HTMLElement;
    expect(el.querySelector('.cmd')?.textContent).toContain('npm run dev');
    expect(el.querySelector('.out')?.textContent).toBe('ready\n');
    await vi.advanceTimersByTimeAsync(1000);
    await flush(f);
    expect(el.querySelector('.out')?.textContent).toBe('ready\nwarn\n');
    expect(out).toHaveBeenLastCalledWith('a1', 'k1', 6);
  });

  it('Stop asks to stop the task; an ended task has no Stop and reads once more', async () => {
    vi.useFakeTimers();
    const t = api();
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: t.a }] });
    const f = TestBed.createComponent(PanelHost);
    await flush(f);
    const el = f.nativeElement as HTMLElement;
    (el.querySelector('.stop') as HTMLElement).click();
    expect(t.a.acpBgTaskStop).toHaveBeenCalledWith('a1', 'k1');
    f.componentInstance.t.set(task({ state: 'done', endedMs: 10_000 }));
    await flush(f);
    expect(el.querySelector('.stop')).toBeNull();
    expect(el.querySelector('.state')?.textContent).toContain('finished');
    const calls = t.a.acpBgTaskOutput.mock.calls.length;
    await vi.advanceTimersByTimeAsync(3000);
    expect(t.a.acpBgTaskOutput.mock.calls.length).toBe(calls + 1);
    (el.querySelector('.close-panel') as HTMLElement).click();
    expect(f.componentInstance.closed).toBe(1);
  });
});
