import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { ActivityRow, HmuxApi, SubagentDto } from './api.service';
import { BurnerListComponent } from './burner-list.component';
import { BurnerPopup } from './burner-popup';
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

  it('does not ask again while an answer is due, except for another lead', async () => {
    let answer!: (rows: ActivityRow[]) => void;
    agentActivity.mockImplementation(() => new Promise((r) => (answer = r)));
    const { f, line } = await render();
    await vi.advanceTimersByTimeAsync(3_000);
    expect(agentActivity.mock.calls).toEqual([['l']]);
    const late = answer;
    f.componentRef.setInput('leadId', 'l2');
    f.detectChanges();
    expect(agentActivity.mock.calls).toEqual([['l'], ['l2']]);
    late([row('a', 3_000, 'old lead')]);
    answer([row('a', 4_000, 'Edit b.ts')]);
    await vi.advanceTimersByTimeAsync(0);
    f.detectChanges();
    expect(line('a').querySelector('.act')!.textContent).toBe('Edit b.ts');
    await vi.advanceTimersByTimeAsync(1_000);
    expect(agentActivity).toHaveBeenCalledTimes(3);
  });

  it('the focused row keeps the focus when it changes group, and the list when it goes', async () => {
    const { f, el, line } = await render();
    document.body.appendChild(el);
    (line('a') as HTMLElement).focus();
    const show = (burners: Burner[]) => {
      f.componentRef.setInput('burners', burners);
      f.detectChanges();
    };
    show(ALL.map((x) => (x.id === 'a' ? b('a', 'quiet') : x)));
    expect(document.activeElement).toBe(line('a'));
    show(ALL.filter((x) => x.id !== 'a'));
    expect(document.activeElement).toBe(el.querySelector('button'));
    el.remove();
  });

  it('a runtime that cannot say keeps the rows', async () => {
    agentActivity.mockRejectedValue('unknown method');
    const { texts, line } = await render();
    expect(texts('.nm').length).toBe(5);
    expect(line('q').querySelector('.time')!.textContent!.trim()).toBe('quiet');
    expect(line('a').querySelector('.act')!.textContent).toBe('');
  });

  it('takes the keyboard when Enter opens it, also when focus had opened it before', async () => {
    const popup = TestBed.inject(BurnerPopup);
    const tab = document.createElement('div');
    popup.open({ leadId: 'l', tab, keyboard: false });
    const { f, el } = await render();
    document.body.appendChild(el);
    expect(el.contains(document.activeElement)).toBe(false);
    popup.open({ leadId: 'l', tab, keyboard: true });
    f.detectChanges();
    expect(document.activeElement).toBe(el.querySelector('button'));
    // A later refresh leaves the focus where the owner moved it.
    const last = Array.from(el.querySelectorAll('button')).at(-1)!;
    last.focus();
    await vi.advanceTimersByTimeAsync(1_000);
    f.componentRef.setInput('burners', [...ALL]);
    f.detectChanges();
    expect(document.activeElement).toBe(last);
    el.remove();
  });

  it('one waiting for the usage limit is in a group of its own', async () => {
    const { texts, line } = await render([b('w', 'limited'), b('a', 'active')]);
    expect(texts('.head')).toEqual(['Active · 1', 'Waiting for limit · 1']);
    expect(line('w').querySelector('.hmx-heat')!.getAttribute('data-heat')).toBe('limited');
    expect(line('w').querySelector('.time')!.textContent!.trim()).toBe('');
  });

  it('a click picks it', async () => {
    const { f, line } = await render();
    const picked: string[] = [];
    f.componentInstance.picked.subscribe((id) => picked.push(id));
    (line('q') as HTMLElement).click();
    expect(picked).toEqual(['q']);
  });
});
