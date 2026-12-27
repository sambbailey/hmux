import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { ActivityRow, HmuxApi, SubagentDto } from './api.service';
import { BurnerListComponent } from './burner-list.component';
import type { Burner } from './burners';

const b = (id: string, state: Burner['state']): Burner => ({ id, name: `n-${id}`, state });
const ALL = [b('a', 'active'), b('s', 'slow'), b('q', 'quiet'), b('n', 'needs_you'), b('a2', 'active')];
const row = (id: string, silentMs: number, lastAction: string | null): ActivityRow => ({ id, silentMs, lastAction });
const done: SubagentDto = { id: 'f', agentType: 'Explore', label: 'n-f', startedMs: 1, running: false, lastMessage: 'All good\nmore' };

describe('BurnerListComponent', () => {
  let agentActivity: ReturnType<typeof vi.fn>;
  beforeEach(() => {
    vi.useFakeTimers();
    agentActivity = vi.fn(async () => [row('a', 3_000, 'Edit a.ts'), row('q', 6 * 60_000, 'Bash cargo build')]);
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { agentActivity } }] });
  });
  afterEach(() => vi.useRealTimers());

  async function render(burners = ALL, finished: SubagentDto[] = []) {
    const f = TestBed.createComponent(BurnerListComponent);
    f.componentRef.setInput('leadId', 'l');
    f.componentRef.setInput('burners', burners);
    f.componentRef.setInput('finished', finished);
    f.detectChanges();
    await vi.advanceTimersByTimeAsync(0);
    f.detectChanges();
    const el = f.nativeElement as HTMLElement;
    const texts = (sel: string) => Array.from(el.querySelectorAll(sel)).map((x) => x.textContent!.trim());
    return { f, el, texts, line: (id: string) => el.querySelector(`[data-sub="${id}"]`)! };
  }

  it('groups them with what needs a look first; empty groups are left out', async () => {
    const all = await render(ALL, [done]);
    expect(all.texts('.head')).toEqual(['Needs you', 'Gone quiet', 'Active · 2', 'Slow · 1', 'Finished']);
    expect(all.texts('.nm')).toEqual(['n-n', 'n-q', 'n-a', 'n-a2', 'n-s', 'n-f']);
    expect((await render([b('a', 'active')])).texts('.head')).toEqual(['Active · 1']);
  });

  it('says what each did last and how long ago', async () => {
    const { line } = await render(ALL, [done]);
    const text = (id: string, sel: string) => line(id).querySelector(sel)?.textContent?.trim();
    expect([text('a', '.act'), text('a', '.time')]).toEqual(['Edit a.ts', '3s']);
    expect([text('q', '.act'), text('q', '.time')]).toEqual(['Bash cargo build', 'quiet 6m']);
    expect(line('q').querySelector('.time')!.classList.contains('quiet')).toBe(true);
    expect(text('f', '.act')).toBe('All good');
  });

  it('asks again every second while open, and not after', async () => {
    const { f } = await render();
    expect(agentActivity.mock.calls).toEqual([['l']]);
    await vi.advanceTimersByTimeAsync(2_000);
    expect(agentActivity).toHaveBeenCalledTimes(3);
    f.destroy();
    await vi.advanceTimersByTimeAsync(5_000);
    expect(agentActivity).toHaveBeenCalledTimes(3);
  });

  it('a runtime that cannot say keeps the rows', async () => {
    agentActivity.mockRejectedValue('unknown method');
    const { texts, line } = await render();
    expect(texts('.nm').length).toBe(5);
    expect(line('q').querySelector('.time')!.textContent!.trim()).toBe('quiet');
    expect(line('a').querySelector('.act')!.textContent).toBe('');
  });

  it('a click picks it', async () => {
    const { f, line } = await render();
    const picked: string[] = [];
    f.componentInstance.picked.subscribe((id) => picked.push(id));
    (line('q') as HTMLElement).click();
    expect(picked).toEqual(['q']);
  });
});
