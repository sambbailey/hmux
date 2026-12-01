import { TestBed } from '@angular/core/testing';
import { Component } from '@angular/core';
import { HmuxApi, SubagentDto, TranscriptBlock, TranscriptChunk, TranscriptStats } from './api.service';
import { SubagentPanelComponent } from './subagent-panel.component';
import { VERBS } from './transcript-status';

const sub: SubagentDto = { id: 's1', agentType: 'general-purpose', label: 'Review the branch', startedMs: 1, running: true };

@Component({
  imports: [SubagentPanelComponent],
  template: `<hmx-subagent-panel agentId="a1" [sub]="sub" (closed)="closed = closed + 1" (messageLead)="msg = msg + 1" />`,
})
class Host {
  sub = sub;
  closed = 0;
  msg = 0;
}

const stats = (first: number | null = null, last: number | null = null, tokens = 0): TranscriptStats => ({ first_ts_ms: first, last_ts_ms: last, out_tokens: tokens, tool_count: 0 });
const chunk = (blocks: TranscriptBlock[], offset: number, s: TranscriptStats = stats()): TranscriptChunk => ({ blocks, stats: s, offset });
const prompt = (text: string): TranscriptBlock => ({ kind: 'prompt', text });
const text = (t: string): TranscriptBlock => ({ kind: 'text', text: t });
const use = (id: string, name: string, arg = ''): TranscriptBlock => ({ kind: 'tool_use', id, name, arg, ts_ms: null });
const useAt = (id: string, name: string, arg: string, ts: number): TranscriptBlock => ({ kind: 'tool_use', id, name, arg, ts_ms: ts });
const res = (id: string, summary: string, body = summary): TranscriptBlock => ({ kind: 'tool_result', tool_use_id: id, is_error: false, summary, text: body, ts_ms: null });

function setup(chunks: TranscriptChunk[], dto: SubagentDto = sub) {
  const fn = vi.fn();
  chunks.forEach((c) => fn.mockResolvedValueOnce(c));
  fn.mockResolvedValue(chunk([], chunks.at(-1)?.offset ?? 0));
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { subagentTranscript: fn } }] });
  const f = TestBed.createComponent(Host);
  f.componentInstance.sub = dto;
  return { f, fn, el: f.nativeElement as HTMLElement };
}
async function flush(f: { detectChanges(): void; whenStable(): Promise<unknown> }) {
  await Promise.resolve();
  f.detectChanges();
  await f.whenStable();
  await Promise.resolve();
  f.detectChanges();
}
const q = (el: HTMLElement, sel: string) => el.querySelector<HTMLElement>(sel);
const qa = (el: HTMLElement, sel: string) => Array.from(el.querySelectorAll<HTMLElement>(sel));

describe('SubagentPanelComponent', () => {
  afterEach(() => vi.useRealTimers());
  it('never grows past its pane (min-width 0 as a flex item)', async () => {
    const t = setup([]);
    await flush(t.f);
    expect(getComputedStyle(q(t.el, 'hmx-subagent-panel')!).minWidth).toBe('0px');
  });


  it('shows "Loading transcript…" until the first read returns', async () => {
    let finish: (c: TranscriptChunk) => void = () => {};
    const fn = vi.fn().mockImplementationOnce(() => new Promise<TranscriptChunk>((res) => (finish = res)));
    fn.mockResolvedValue(chunk([], 10));
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { subagentTranscript: fn } }] });
    const f = TestBed.createComponent(Host);
    f.detectChanges();
    const el = f.nativeElement as HTMLElement;
    expect(q(el, '.loading')!.textContent).toContain('Loading transcript');
    finish(chunk([prompt('go')], 10));
    await flush(f);
    expect(q(el, '.loading')).toBeNull();
    expect(q(el, '.prompt-text')!.textContent).toContain('go');
  });

  it('an empty transcript stops loading and a failed first read shows the note instead', async () => {
    const empty = setup([chunk([], 0)]);
    empty.f.detectChanges();
    await flush(empty.f);
    expect(q(empty.el, '.loading')).toBeNull();
    TestBed.resetTestingModule();
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { subagentTranscript: vi.fn().mockRejectedValue('transcript not found') } }] });
    const f = TestBed.createComponent(Host);
    f.detectChanges();
    await flush(f);
    const el = f.nativeElement as HTMLElement;
    expect(q(el, '.loading')).toBeNull();
    expect(q(el, '.note')!.textContent).toContain('transcript not found');
  });

  it('header reads "From main · <label>", shows the meta, and has no input field', async () => {
    const { f, el } = setup([chunk([prompt('Do it')], 10)]);
    f.detectChanges();
    await flush(f);
    expect(q(el, '.title')!.textContent).toContain('From main · Review the branch');
    expect(q(el, '.meta')!.textContent).toContain('running');
    expect(el.querySelector('input, textarea')).toBeNull();
  });

  it('clips a long prompt and offers an expand control', async () => {
    const long = Array.from({ length: 12 }, (_, i) => `line ${i}`).join('\n');
    const { f, el } = setup([chunk([prompt(long)], 10)]);
    f.detectChanges();
    await flush(f);
    expect(q(el, '.prompt-text')!.textContent).toContain('line 0');
    expect(q(el, '.prompt')!.classList.contains('open')).toBe(false);
    q(el, '.expand-prompt')!.click();
    f.detectChanges();
    expect(q(el, '.prompt')!.classList.contains('open')).toBe(true);
  });

  it('a short prompt has no expand control', async () => {
    const { f, el } = setup([chunk([prompt('short one')], 5)]);
    f.detectChanges();
    await flush(f);
    expect(q(el, '.expand-prompt')).toBeNull();
  });

  it('a finished group shows a summary and expands to ● Name(arg) with an indented ⎿ result', async () => {
    const { f, el } = setup([chunk([prompt('go'), use('a', 'Bash', 'ls'), res('a', 'file.txt'), use('b', 'Bash', 'pwd'), res('b', '/tmp')], 99)], { ...sub, running: false });
    f.detectChanges();
    await flush(f);
    expect(q(el, '.group-head')!.textContent).toContain('Ran 2 shell commands');
    expect(qa(el, '.call')).toHaveLength(0);
    q(el, '.group-head')!.click();
    f.detectChanges();
    const calls = qa(el, '.call');
    expect(calls).toHaveLength(2);
    expect(calls[0].textContent).toContain('●');
    expect(calls[0].textContent).toContain('Bash(ls)');
    expect(qa(el, '.call-result')[0].textContent).toContain('⎿ file.txt');
  });

  it('the active group is expanded and shows the running tool', async () => {
    const { f, el } = setup([chunk([prompt('go'), use('a', 'Bash', 'sleep 25')], 20)]);
    f.detectChanges();
    await flush(f);
    expect(qa(el, '.call')).toHaveLength(1);
    expect(q(el, '.call')!.textContent).toContain('Bash(sleep 25)');
    expect(q(el, '.call-result')!.textContent).toContain('running');
  });

  it('thinking is collapsed by default', async () => {
    const { f, el } = setup([chunk([prompt('go'), { kind: 'thinking', text: 'pondering things' }], 20)]);
    f.detectChanges();
    await flush(f);
    const d = q(el, 'details.thinking') as HTMLDetailsElement;
    expect(d).not.toBeNull();
    expect(d.open).toBe(false);
  });

  it('a long result shows only a preview with "show more"', async () => {
    const body = 'x'.repeat(2000);
    const { f, el } = setup([chunk([prompt('go'), use('a', 'Bash', 'cat big'), res('a', 'xxxx', body)], 40)], { ...sub, running: false });
    f.detectChanges();
    await flush(f);
    q(el, '.group-head')!.click();
    f.detectChanges();
    q(el, '.call')!.click();
    f.detectChanges();
    expect(q(el, '.call-text')!.textContent!.length).toBeLessThan(2000);
    q(el, '.show-more')!.click();
    f.detectChanges();
    expect(q(el, '.call-text')!.textContent!.length).toBe(2000);
    expect(q(el, '.show-more')).toBeNull();
  });

  it('status line shows "<verb>… (elapsed · ↓ tokens)" while running', async () => {
    vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
    vi.setSystemTime(40_000);
    const { f, el } = setup([chunk([prompt('go')], 10, stats(0, 30_000, 77_100))]);
    f.detectChanges();
    await flush(f);
    const line = q(el, '.status')!.textContent!;
    expect(line).toMatch(/… \(40s · ↓ 77\.1k\)/);
    expect(VERBS.some((v) => line.startsWith(v))).toBe(true);
  });

  it('status line shows "Done in … · … tokens" when finished', async () => {
    const { f, el } = setup([chunk([prompt('go')], 10, stats(0, 40_000, 77_100))], { ...sub, running: false });
    f.detectChanges();
    await flush(f);
    expect(q(el, '.status')!.textContent).toContain('Done in 40s · 77.1k tokens');
  });

  it('shows no status line before any timestamp is known', async () => {
    const { f, el } = setup([chunk([prompt('go')], 10)]);
    f.detectChanges();
    await flush(f);
    expect(q(el, '.status')).toBeNull();
  });

  it('shows "no activity for Ns" when running and the last record is older than 30 s', async () => {
    vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
    vi.setSystemTime(100_000);
    const { f, el } = setup([chunk([prompt('go')], 10, stats(0, 40_000, 5))]);
    f.detectChanges();
    await flush(f);
    expect(q(el, '.stuck')!.textContent).toContain('no activity for 1m 00s');
    TestBed.resetTestingModule();
    const fresh = setup([chunk([prompt('go')], 10, stats(0, 95_000, 5))]);
    fresh.f.detectChanges();
    await flush(fresh.f);
    expect(q(fresh.el, '.stuck')).toBeNull();
  });

  it('names the running tool and how long it has run instead of "no activity" while a call is in flight', async () => {
    vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
    vi.setSystemTime(100_000);
    const { f, el } = setup([chunk([prompt('go'), useAt('a', 'Bash', 'sleep 60', 40_000)], 10, stats(0, 40_000, 5))]);
    f.detectChanges();
    await flush(f);
    expect(q(el, '.running-tool')!.textContent).toContain('Bash running for 1m 00s');
    expect(q(el, '.stuck')).toBeNull();
  });

  it('shows no running tool for a finished subagent', async () => {
    vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
    vi.setSystemTime(100_000);
    const { f, el } = setup([chunk([prompt('go'), useAt('a', 'Bash', 'sleep 60', 40_000)], 10, stats(0, 40_000, 5))], { ...sub, running: false });
    f.detectChanges();
    await flush(f);
    expect(q(el, '.running-tool')).toBeNull();
  });

  it('a finished subagent never shows a call as running, and its last group is not forced open', async () => {
    const { f, el } = setup([chunk([prompt('go'), use('a', 'Bash', 'sleep 60')], 10)], { ...sub, running: false });
    f.detectChanges();
    await flush(f);
    expect(qa(el, '.call')).toHaveLength(0);
    q(el, '.group-head')!.click();
    f.detectChanges();
    expect(q(el, '.call-result')!.textContent).toContain('no result');
    expect(q(el, '.call-result')!.textContent).not.toContain('running');
    expect(q(el, '.dot')!.classList.contains('run')).toBe(false);
  });

  it('call lines are buttons that report whether their result is open', async () => {
    const { f, el } = setup([chunk([prompt('go'), use('a', 'Bash', 'ls'), res('a', 'ok', 'full output')], 10)], { ...sub, running: false });
    f.detectChanges();
    await flush(f);
    q(el, '.group-head')!.click();
    f.detectChanges();
    const call = q(el, '.call')!;
    expect(call.tagName).toBe('BUTTON');
    expect(call.getAttribute('aria-expanded')).toBe('false');
    call.click();
    f.detectChanges();
    expect(q(el, '.call')!.getAttribute('aria-expanded')).toBe('true');
    expect(q(el, '.call-text')!.textContent).toContain('full output');
  });

  it('keeps the prompt and only the latest 1000 blocks, with a hidden-blocks marker', async () => {
    const many: TranscriptBlock[] = [prompt('the job'), ...Array.from({ length: 1005 }, (_, i) => text(`t${i}`))];
    const { f, el } = setup([chunk(many, 1000)]);
    f.detectChanges();
    await flush(f);
    expect(q(el, '.prompt-text')!.textContent).toContain('the job');
    expect(q(el, '.hidden-note')!.textContent).toContain('5 earlier blocks hidden');
    const texts = qa(el, '.text-block').map((e) => e.textContent!.trim());
    expect(texts).toHaveLength(1000);
    expect(texts[0]).toBe('t5');
    expect(texts.at(-1)).toBe('t1004');
  });

  it('polls every 500 ms from the returned offset, appending blocks, and stops when destroyed', async () => {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] });
    const { f, fn, el } = setup([chunk([prompt('first')], 10), chunk([text('second')], 25)]);
    f.detectChanges();
    await flush(f);
    expect(fn).toHaveBeenLastCalledWith('a1', 's1', 0);
    vi.advanceTimersByTime(500);
    await flush(f);
    expect(fn).toHaveBeenLastCalledWith('a1', 's1', 10);
    expect(q(el, '.prompt-text')!.textContent).toContain('first');
    expect(q(el, '.text-block')!.textContent).toContain('second');
    f.destroy();
    const calls = fn.mock.calls.length;
    vi.advanceTimersByTime(5000);
    expect(fn.mock.calls.length).toBe(calls);
  });

  it('close and Message via lead emit', async () => {
    const { f, el } = setup([chunk([], 0)]);
    f.detectChanges();
    await flush(f);
    el.querySelector<HTMLButtonElement>('button.msg-lead')!.click();
    el.querySelector<HTMLButtonElement>('button.close-panel')!.click();
    expect(f.componentInstance.msg).toBe(1);
    expect(f.componentInstance.closed).toBe(1);
  });

  it('a failing read shows a note and keeps polling quietly', async () => {
    TestBed.configureTestingModule({
      providers: [{ provide: HmuxApi, useValue: { subagentTranscript: vi.fn().mockRejectedValue('transcript not found') } }],
    });
    const f = TestBed.createComponent(Host);
    f.detectChanges();
    await flush(f);
    expect((f.nativeElement as HTMLElement).querySelector('.note')!.textContent).toContain('transcript not found');
  });
});
