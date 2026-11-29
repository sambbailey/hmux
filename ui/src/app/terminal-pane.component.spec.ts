import { vi } from 'vitest';

const term = vi.hoisted(() => ({
  loadAddon: vi.fn(),
  open: vi.fn(),
  write: vi.fn(),
  dispose: vi.fn(),
  onData: vi.fn(),
  focus: vi.fn(),
  attachCustomKeyEventHandler: vi.fn(),
  cols: 100,
  rows: 30,
  textarea: undefined,
  options: undefined as unknown,
}));
vi.mock('@xterm/xterm', () => ({
  Terminal: class {
    constructor(opts: unknown) {
      term.options = opts;
      return term as any;
    }
  },
}));
vi.mock('@xterm/addon-fit', () => ({ FitAddon: class { fit() {} } }));
vi.mock('@xterm/addon-webgl', () => ({ WebglAddon: class {} }));

import { TestBed } from '@angular/core/testing';
import { HmuxApi } from './api.service';
import { PANE_BG, TERMINAL_THEME, TerminalPaneComponent, quietTextInput } from './terminal-pane.component';

class FakeRO {
  observe() {}
  disconnect() {}
}

describe('TerminalPaneComponent', () => {
  const api = {
    attachPane: vi.fn(async (..._a: unknown[]): Promise<number> => 5),
    detachPane: vi.fn(async (..._a: unknown[]) => {}),
    writePane: vi.fn(async (..._a: unknown[]) => {}),
    resizePane: vi.fn(async (..._a: unknown[]) => {}),
    setFocusedAgent: vi.fn(async (..._a: unknown[]) => {}),
    onPaneExited: vi.fn(async (..._a: unknown[]) => () => {}),
    onFocusAgent: vi.fn(async (..._a: unknown[]) => () => {}),
  };
  beforeEach(() => {
    vi.stubGlobal('ResizeObserver', FakeRO);
    Object.values(api).forEach((m) => m.mockClear());
    term.onData.mockClear();
    term.focus.mockClear();
    term.attachCustomKeyEventHandler.mockClear();
    api.attachPane.mockImplementation(async () => 5);
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  });

  function make() {
    const f = TestBed.createComponent(TerminalPaneComponent);
    f.componentRef.setInput('agentId', 'a1');
    f.detectChanges();
    return f;
  }

  it('quiet_text_input_disables_macos_writing_helpers', () => {
    const ta = document.createElement('textarea');
    quietTextInput(ta);
    expect(ta.getAttribute('writingsuggestions')).toBe('false');
    expect(ta.getAttribute('autocorrect')).toBe('off');
    expect(ta.getAttribute('autocapitalize')).toBe('off');
    expect(ta.getAttribute('autocomplete')).toBe('off');
    expect(ta.spellcheck).toBe(false);
  });

  it('theme_defines_all_ansi_colours_and_ui_keys', () => {
    const keys = [
      'background', 'foreground', 'cursor', 'selectionBackground',
      'black', 'red', 'green', 'yellow', 'blue', 'magenta', 'cyan', 'white',
      'brightBlack', 'brightRed', 'brightGreen', 'brightYellow',
      'brightBlue', 'brightMagenta', 'brightCyan', 'brightWhite',
    ];
    for (const k of keys) {
      expect(TERMINAL_THEME[k as keyof typeof TERMINAL_THEME], k).toMatch(/^(#[0-9a-f]{6}|rgba\()/i);
    }
    expect(TERMINAL_THEME.background).toBe(PANE_BG);
  });

  function contrast(a: string, b: string): number {
    const lum = (h: string) => {
      const c = [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16) / 255);
      const [r, g, bl] = c.map((x) => (x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4));
      return 0.2126 * r + 0.7152 * g + 0.0722 * bl;
    };
    const [hi, lo] = [lum(a), lum(b)].sort((x, y) => y - x);
    return (hi + 0.05) / (lo + 0.05);
  }

  it('theme_matches_app_tokens_and_dim_text_is_readable', () => {
    // Same hues as the status tokens in styles.css.
    expect(PANE_BG).toBe('#0a0a0b');
    expect(TERMINAL_THEME.yellow).toBe('#f5a524');
    expect(TERMINAL_THEME.red).toBe('#ef6a6f');
    expect(TERMINAL_THEME.green).toBe('#45c46e');
    expect(TERMINAL_THEME.blue).toBe('#4c8dff');
    expect(contrast(TERMINAL_THEME.foreground, PANE_BG)).toBeGreaterThanOrEqual(7);
    // Dim text (SGR 90 / faint) must meet AA on the pane.
    expect(contrast(TERMINAL_THEME.brightBlack, PANE_BG)).toBeGreaterThanOrEqual(4.5);
  });

  it('font_stack_prefers_system_monospace', () => {
    make();
    expect((term.options as { fontFamily: string }).fontFamily).toMatch(/^ui-monospace, "SF Mono"/);
  });

  it('passes_theme_to_terminal', () => {
    make();
    expect((term.options as { theme?: unknown }).theme).toBe(TERMINAL_THEME);
  });

  it('fit_host_has_no_padding_or_border', () => {
    const f = make();
    const host = (f.nativeElement as HTMLElement).querySelector('.host') as HTMLElement;
    const cs = getComputedStyle(host);
    for (const side of ['Top', 'Right', 'Bottom', 'Left']) {
      expect(cs.getPropertyValue(`padding-${side.toLowerCase()}`) || '0px', `padding-${side}`).toBe('0px');
      expect(cs.getPropertyValue(`border-${side.toLowerCase()}-width`) || '0px', `border-${side}`).toMatch(/^0(px)?$/);
    }
  });

  it('attaches_on_init', () => {
    make();
    expect(api.attachPane).toHaveBeenCalledWith('a1', 100, 30, expect.any(Function));
  });

  it('detaches_its_own_attach_generation_on_destroy', async () => {
    const f = make();
    await new Promise((r) => setTimeout(r));
    f.destroy();
    expect(api.detachPane).toHaveBeenCalledWith('a1', 5);
    expect(term.dispose).toHaveBeenCalled();
  });

  it('destroyed_before_attach_resolves_detaches_once_it_does', async () => {
    let resolve!: (g: number) => void;
    api.attachPane.mockImplementation(() => new Promise<number>((r) => (resolve = r)));
    const f = make();
    f.destroy();
    expect(api.detachPane).not.toHaveBeenCalled();
    resolve(9);
    await new Promise((r) => setTimeout(r));
    expect(api.detachPane).toHaveBeenCalledWith('a1', 9);
  });

  it('restart_remount_replaced_pane_detaches_only_its_old_generation', async () => {
    // Old pane (gen 5) and its replacement (gen 6) for the same agent: the
    // old pane's detach names gen 5, which the backend ignores once gen 6
    // is attached, whatever order the IPC calls arrive in.
    const old = make();
    await new Promise((r) => setTimeout(r));
    api.attachPane.mockImplementation(async () => 6);
    make();
    await new Promise((r) => setTimeout(r));
    old.destroy();
    expect(api.detachPane).toHaveBeenCalledTimes(1);
    expect(api.detachPane).toHaveBeenCalledWith('a1', 5);
  });

  it('forwards_typed_data', () => {
    make();
    const cb = term.onData.mock.calls[0][0] as (d: string) => void;
    cb('ls\r');
    expect(api.writePane).toHaveBeenCalledWith('a1', 'ls\r');
  });

  it('focuses_terminal_and_reports_focus_on_mount', async () => {
    const f = make();
    await f.whenStable();
    expect(term.focus).toHaveBeenCalled();
    expect(api.setFocusedAgent).toHaveBeenCalledWith('a1');
    f.destroy();
  });

  it('clears_backend_focus_on_destroy_if_still_focused', async () => {
    const f = make();
    await f.whenStable();
    api.setFocusedAgent.mockClear();
    f.destroy();
    expect(api.setFocusedAgent).toHaveBeenCalledWith(null);
  });

  it('does_not_clear_focus_owned_by_another_pane', async () => {
    const a = make();
    await a.whenStable();
    const b = TestBed.createComponent(TerminalPaneComponent);
    b.componentRef.setInput('agentId', 'a2');
    b.detectChanges();
    await b.whenStable();
    api.setFocusedAgent.mockClear();
    a.destroy();
    expect(api.setFocusedAgent).not.toHaveBeenCalledWith(null);
    b.destroy();
  });

  it('focus_agent_event_focuses_matching_pane', async () => {
    let cb: ((e: { agentId: string }) => void) | undefined;
    api.onFocusAgent.mockImplementation(async (fn: any) => ((cb = fn), () => {}));
    const f = make();
    await f.whenStable();
    term.focus.mockClear();
    cb!({ agentId: 'other' });
    expect(term.focus).not.toHaveBeenCalled();
    cb!({ agentId: 'a1' });
    expect(term.focus).toHaveBeenCalled();
    f.destroy();
  });

  it('shows_error_when_attach_fails', async () => {
    api.attachPane.mockImplementation(async () => {
      throw 'pane boom';
    });
    const f = make();
    await f.whenStable();
    await new Promise((r) => setTimeout(r));
    f.detectChanges();
    expect((f.nativeElement as HTMLElement).textContent).toContain('pane boom');
    f.destroy();
  });

  it('resizes_after_attach_resolves', async () => {
    const f = make();
    await f.whenStable();
    expect(api.resizePane).toHaveBeenCalledWith('a1', 100, 30);
    f.destroy();
  });

  it('font_size_defaults_to_13_and_uses_the_input', () => {
    make();
    expect((term.options as { fontSize: number }).fontSize).toBe(13);
    const f = TestBed.createComponent(TerminalPaneComponent);
    f.componentRef.setInput('agentId', 'a1');
    f.componentRef.setInput('fontSize', 16);
    f.detectChanges();
    expect((term.options as { fontSize: number }).fontSize).toBe(16);
  });

  it('font_size_change_applies_live_and_resizes', async () => {
    const f = make();
    await f.whenStable();
    api.resizePane.mockClear();
    f.componentRef.setInput('fontSize', 18);
    f.detectChanges();
    await f.whenStable();
    expect((term.options as { fontSize: number }).fontSize).toBe(18);
    expect(api.resizePane).toHaveBeenCalledWith('a1', 100, 30);
    f.destroy();
  });

  it('terminal_ignores_shortcut_keys', () => {
    make();
    expect(term.attachCustomKeyEventHandler).toHaveBeenCalledTimes(1);
    const handler = term.attachCustomKeyEventHandler.mock.calls[0][0] as (e: KeyboardEvent) => boolean;
    const key = (code: string, mods: KeyboardEventInit = {}) =>
      handler(new KeyboardEvent('keydown', { code, ...mods }));
    expect(key('Digit1', { metaKey: true })).toBe(false);
    expect(key('Digit3', { metaKey: true, altKey: true })).toBe(false);
    expect(key('Comma', { metaKey: true })).toBe(false);
    expect(key('KeyT', { metaKey: true })).toBe(false);
    expect(key('KeyT', { metaKey: true, shiftKey: true })).toBe(false);
    expect(key('KeyT')).toBe(true);
    expect(key('KeyA')).toBe(true);
    expect(key('Digit1')).toBe(true);
  });
});
