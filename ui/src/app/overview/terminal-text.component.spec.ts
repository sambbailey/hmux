import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { ServerCalls } from './server-calls.service';
import { TerminalTextComponent } from './terminal-text.component';

describe('TerminalTextComponent', () => {
  let terminalText: ReturnType<typeof vi.fn>;
  beforeEach(() => {
    vi.useFakeTimers();
    terminalText = vi.fn(async () => '$ npm test\nok');
    TestBed.configureTestingModule({ providers: [{ provide: ServerCalls, useValue: { terminalText } }] });
  });
  afterEach(() => vi.useRealTimers());

  async function render(machine: string | null = null) {
    const f = TestBed.createComponent(TerminalTextComponent);
    f.componentRef.setInput('agentId', 't1');
    f.componentRef.setInput('machine', machine);
    const pass = async (ms = 0) => {
      f.detectChanges();
      await vi.advanceTimersByTimeAsync(ms);
      f.detectChanges();
    };
    await pass();
    return { f, pass, el: f.nativeElement as HTMLElement };
  }

  it('shows the text, and asks again every 2 s while it exists', async () => {
    const { f, pass, el } = await render();
    expect(el.querySelector('pre.mono')!.textContent).toBe('$ npm test\nok');
    terminalText.mockResolvedValue('$ npm test\nok\n$ ');
    await pass(2000);
    expect(el.querySelector('pre')!.textContent).toContain('ok\n$ ');
    expect(terminalText).toHaveBeenCalledTimes(2);
    f.destroy();
    await vi.advanceTimersByTimeAsync(6000);
    expect(terminalText).toHaveBeenCalledTimes(2);
  });

  it('asks one at a time, and drops an answer about another tab', async () => {
    let answer: (t: string) => void = () => {};
    terminalText.mockImplementation(() => new Promise<string>((r) => (answer = r)));
    const { f, pass, el } = await render();
    await pass(6000);
    expect(terminalText).toHaveBeenCalledTimes(1);
    const late = answer;
    f.componentRef.setInput('agentId', 't2');
    await pass();
    expect(terminalText).toHaveBeenLastCalledWith('t2');
    answer('two');
    await pass();
    late('one');
    await pass();
    expect(el.querySelector('pre')!.textContent).toBe('two');
  });

  it('stays at the end, unless scrolled up', async () => {
    const { pass, el } = await render();
    const pre = el.querySelector('pre')!;
    Object.defineProperty(pre, 'scrollHeight', { value: 1000, configurable: true });
    Object.defineProperty(pre, 'clientHeight', { value: 200, configurable: true });
    terminalText.mockResolvedValue('more');
    await pass(2000);
    expect(pre.scrollTop).toBe(1000);
    pre.scrollTop = 300;
    pre.dispatchEvent(new Event('scroll'));
    terminalText.mockResolvedValue('even more');
    await pass(2000);
    expect(pre.scrollTop).toBe(300);
  });

  it('says when that machine’s hmux is too old, and when the tab is not running', async () => {
    // A remote's error is its message alone.
    terminalText.mockRejectedValue('no such method: terminal_text');
    expect((await render('build-box')).el.textContent).toContain('Update hmux on build-box to see this here.');
    terminalText.mockRejectedValue('tmux capture-pane failed: no such session');
    expect((await render()).el.textContent).toContain('No output: the terminal is not running.');
  });

  it('keeps the last text when a later look fails', async () => {
    const { pass, el } = await render();
    terminalText.mockRejectedValue('timeout');
    await pass(2000);
    expect(el.querySelector('pre')!.textContent).toContain('npm test');
  });
});
