import { TestBed } from '@angular/core/testing';
import { describe, expect, it, vi } from 'vitest';
import { Phase } from './server-state';
import { StartScreenComponent } from './start-screen.component';
import { StartError } from './transport-server';

const base: StartError = { code: 'none', message: 'no answer', app: '0.4.21', server: '0.4.20', port: 47600, program: 'node', log: ['one', 'two'] };

function render(phase: Phase, error: Partial<StartError> | null = null, product = 'hmux') {
  const f = TestBed.createComponent(StartScreenComponent);
  f.componentRef.setInput('phase', phase);
  f.componentRef.setInput('error', error && { ...base, ...error });
  f.componentRef.setInput('product', product);
  f.detectChanges();
  const el = f.nativeElement as HTMLElement;
  const text = (s: string) => [...el.querySelectorAll(s)].map((e) => e.textContent!.trim());
  return { f, el, text };
}

describe('StartScreenComponent', () => {
  it('says it is starting, then that it is slow', () => {
    expect(render('starting').el.textContent!.trim()).toBe('Starting hmux…');
    const slow = render('slow', null, 'hmux QA');
    expect(slow.el.textContent).toContain('Starting hmux QA…');
    expect(slow.el.textContent).toContain('This is taking longer than usual.');
  });

  const cards: [StartError['code'], string, string, string, string[]][] = [
    ['none', 'hmux didn’t start', 'hmux tried for 15 seconds and got no answer. Try again. If it keeps happening, the log may say why.',
      'Agents that were working may still be running. You’ll see them here once hmux starts.', ['Try again']],
    ['off', 'hmux is switched off in Login Items', 'hmux runs your agents in the background, and macOS is blocking that. In System Settings, open Login Items and switch hmux on. Then come back and try again.',
      'No agent can start until hmux is switched on.', ['Open Login Items', 'Try again']],
    ['port', 'Another program is in the way', '“node” is using port 47600 on this Mac, and hmux needs it to start. Quit “node”, then try again.',
      'Agents that were working may still be running. You’ll see them here once hmux starts.', ['Try again']],
    ['newer', 'This is an older hmux', 'hmux 0.4.20 is already running on this Mac, and this app is 0.4.21. Quit this one and open the newer app.',
      'Your agents are still running.', ['Quit this app', 'Try again']],
    ['older', 'The update didn’t finish', 'This app is hmux 0.4.21, but the part that runs your agents is still 0.4.20. Try again to restart that part.',
      'Your agents are still running, and a restart doesn’t stop them.', ['Try again']],
  ];

  it.each(cards)('%s shows its card and buttons', (code, title, why, agents, buttons) => {
    const c = render('error', { code });
    expect(c.text('h4')).toEqual([title]);
    expect(c.text('p')).toEqual([why, agents]);
    expect(c.text('.btns button')).toEqual(buttons);
    expect(!!c.el.querySelector('.log')).toBe(code === 'none');
    expect(c.text('.logh .toggle')).toEqual([code === 'none' ? 'Log' : 'Show log']);
  });

  it('opens a folded log with Copy and Show in Finder', () => {
    const c = render('error', { code: 'off' });
    const copied = vi.fn();
    const shown = vi.fn();
    c.f.componentInstance.copy.subscribe(copied);
    c.f.componentInstance.showLog.subscribe(shown);
    c.el.querySelector<HTMLButtonElement>('.logh .toggle')!.click();
    c.f.detectChanges();
    expect(c.el.querySelector('.log')!.textContent).toBe('one\ntwo');
    const [copy, finder] = c.el.querySelectorAll<HTMLButtonElement>('.logh .r button');
    expect([copy.textContent, finder.textContent]).toEqual(['Copy', 'Show in Finder']);
    copy.click();
    finder.click();
    expect(copied).toHaveBeenCalledWith('one\ntwo');
    expect(shown).toHaveBeenCalled();
  });

  /** An `off` card on the page, its log opened, 100px of lines in a 40px box. */
  function opened() {
    const c = render('error', { code: 'off' });
    document.body.append(c.el);
    c.el.querySelector<HTMLButtonElement>('.logh .toggle')!.click();
    c.f.detectChanges();
    const lines = c.el.querySelector<HTMLElement>('.lines')!;
    Object.defineProperty(lines, 'scrollHeight', { value: 100 });
    Object.defineProperty(lines, 'clientHeight', { value: 40 });
    const update = async (e: Partial<StartError>) => {
      c.f.componentRef.setInput('error', { ...base, code: 'off', ...e });
      c.f.detectChanges();
      await Promise.resolve();
    };
    return { ...c, lines, update };
  }

  it('the same reason again keeps the log as the user left it', async () => {
    const c = opened();
    await Promise.resolve();
    c.lines.focus();
    c.lines.scrollTop = 10;
    for (const log of [['one', 'two'], ['one', 'two', 'three']]) {
      await c.update({ log });
      expect(c.el.querySelector('.lines')).toBe(c.lines);
      expect(document.activeElement).toBe(c.lines);
      expect(c.lines.scrollTop).toBe(10);
    }
    expect(c.lines.textContent).toBe('one\ntwo\nthree');
    // At the end, it follows new lines.
    c.lines.scrollTop = 60;
    await c.update({ log: ['four'] });
    expect(c.lines.scrollTop).toBe(100);
    c.el.remove();
  });

  it('new lines wait while text in the log is selected; Copy has them', async () => {
    const c = opened();
    const copied = vi.fn();
    c.f.componentInstance.copy.subscribe(copied);
    const sel = window.getSelection()!;
    sel.selectAllChildren(c.lines);
    await c.update({ log: ['one', 'two', 'three'] });
    expect(sel.toString()).toBe('one\ntwo');
    c.el.querySelector<HTMLButtonElement>('.logh .r button')!.click();
    expect(copied).toHaveBeenCalledWith('one\ntwo\nthree');
    sel.removeAllRanges();
    await c.update({ log: ['one', 'two', 'three', 'four'] });
    expect(c.lines.textContent).toBe('one\ntwo\nthree\nfour');
    c.el.remove();
  });

  it('a log the user folded stays folded, until the reason changes', async () => {
    const c = render('error', { code: 'none' });
    c.el.querySelector<HTMLButtonElement>('.logh .toggle')!.click();
    c.f.componentRef.setInput('error', { ...base });
    c.f.detectChanges();
    expect(c.el.querySelector('.log')).toBeNull();
    c.f.componentRef.setInput('error', { ...base, code: 'off' });
    c.f.detectChanges();
    c.f.componentRef.setInput('error', { ...base });
    c.f.detectChanges();
    expect(c.el.querySelector('.log')).not.toBeNull();
  });

  it('each button asks for its own thing', () => {
    const c = render('error', { code: 'newer' });
    const off = render('error', { code: 'off' });
    const quit = vi.fn();
    const retry = vi.fn();
    const login = vi.fn();
    c.f.componentInstance.quit.subscribe(quit);
    c.f.componentInstance.retry.subscribe(retry);
    off.f.componentInstance.loginItems.subscribe(login);
    c.el.querySelectorAll<HTMLButtonElement>('.btns button').forEach((b) => b.click());
    off.el.querySelector<HTMLButtonElement>('.btns button')!.click();
    expect([quit.mock.calls.length, retry.mock.calls.length, login.mock.calls.length]).toEqual([1, 1, 1]);
  });

  it('is the no-answer card when no reason is known', () => {
    expect(render('error', null).text('h4')).toEqual(['hmux didn’t start']);
  });
});
