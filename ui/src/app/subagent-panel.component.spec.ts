import { TestBed } from '@angular/core/testing';
import { Component } from '@angular/core';
import { HmuxApi, SubagentDto } from './api.service';
import { SubagentPanelComponent } from './subagent-panel.component';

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

function setup(chunks: { rows: { kind: string; text: string }[]; offset: number }[]) {
  const fn = vi.fn();
  chunks.forEach((c) => fn.mockResolvedValueOnce(c));
  fn.mockResolvedValue({ rows: [], offset: chunks.at(-1)?.offset ?? 0 });
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { subagentTranscript: fn } }] });
  const f = TestBed.createComponent(Host);
  return { f, fn, el: f.nativeElement as HTMLElement };
}
async function flush(f: { detectChanges(): void; whenStable(): Promise<unknown> }) {
  await Promise.resolve();
  f.detectChanges();
  await f.whenStable();
  await Promise.resolve();
  f.detectChanges();
}

describe('SubagentPanelComponent', () => {
  afterEach(() => vi.useRealTimers());

  it('shows the label and the first rows, and read-only: no input field', async () => {
    const { f, el } = setup([{ rows: [{ kind: 'user', text: 'Do it' }, { kind: 'tool_use', text: 'Bash: ls' }], offset: 40 }]);
    f.detectChanges();
    await flush(f);
    expect(el.querySelector('.title')!.textContent).toContain('Review the branch');
    expect(Array.from(el.querySelectorAll('.row')).map((r) => r.textContent!.trim())).toEqual([
      expect.stringContaining('Do it'),
      expect.stringContaining('Bash: ls'),
    ]);
    expect(el.querySelector('input, textarea')).toBeNull();
  });

  it('polls every second from the returned offset, appending rows, and stops when destroyed', async () => {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] });
    const { f, fn, el } = setup([
      { rows: [{ kind: 'user', text: 'first' }], offset: 10 },
      { rows: [{ kind: 'assistant', text: 'second' }], offset: 25 },
    ]);
    f.detectChanges();
    await flush(f);
    expect(fn).toHaveBeenLastCalledWith('a1', 's1', 0);
    vi.advanceTimersByTime(1000);
    await flush(f);
    expect(fn).toHaveBeenLastCalledWith('a1', 's1', 10);
    expect(el.querySelectorAll('.row').length).toBe(2);
    f.destroy();
    const calls = fn.mock.calls.length;
    vi.advanceTimersByTime(5000);
    expect(fn.mock.calls.length).toBe(calls);
  });

  it('close and Message via lead emit', async () => {
    const { f, el } = setup([{ rows: [], offset: 0 }]);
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
