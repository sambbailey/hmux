import { vi } from 'vitest';

const queryDisposed = vi.hoisted(() => vi.fn());
const term = vi.hoisted(() => ({
  loadAddon: vi.fn(),
  open: vi.fn(),
  write: vi.fn(),
  dispose: vi.fn(),
  onData: vi.fn(),
  onBinary: vi.fn(),
  focus: vi.fn(),
  attachCustomKeyEventHandler: vi.fn(),
  parser: {
    registerOscHandler: vi.fn((..._a: unknown[]) => ({ dispose: queryDisposed })),
    registerCsiHandler: vi.fn((..._a: unknown[]) => ({ dispose: queryDisposed })),
  },
  buffer: { onBufferChange: vi.fn() },
  hasSelection: vi.fn(() => false),
  getSelection: vi.fn(() => ''),
  paste: vi.fn(),
  input: vi.fn(),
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
vi.mock('@xterm/addon-web-links', () => ({
  WebLinksAddon: class {
    constructor(public handler: (e: MouseEvent, uri: string) => void) {}
  },
}));

import { TestBed } from '@angular/core/testing';
import { HmuxApi } from './api.service';
import type { Attached } from './transport';
import { PaneClipboard } from './clipboard';
import { PaneLoading } from './pane-loading.service';
import { quietTextInput } from './quiet-input';
import { TerminalPaneComponent } from './terminal-pane.component';
import { PANE_BG, TERMINAL_THEMES } from './terminal-themes';
import { VoiceService } from './voice.service';
import { fakeVoice } from './voice.testing';

const TERMINAL_THEME = TERMINAL_THEMES.dark as Record<string, string> & {
  background: string; foreground: string; yellow: string; red: string; green: string; blue: string; brightBlack: string;
};
import { BoardConfirmService } from './board/board-confirm.service';
import { AboutYouDto } from './api.service';

class FakeRO {
  observe() {}
  disconnect() {}
}

describe('TerminalPaneComponent', () => {
  const api = {
    attachPane: vi.fn(async (..._a: unknown[]): Promise<Attached> => ({ gen: 5, native: true })),
    detachPane: vi.fn(async (..._a: unknown[]) => {}),
    writePane: vi.fn(async (..._a: unknown[]) => {}),
    resizePane: vi.fn(async (..._a: unknown[]) => {}),
    paneColors: vi.fn(async (..._a: unknown[]) => {}),
    setFocusedAgent: vi.fn(async (..._a: unknown[]) => {}),
    onPaneExited: vi.fn(async (..._a: unknown[]) => () => {}),
    onFocusAgent: vi.fn(async (..._a: unknown[]) => () => {}),
    openUrl: vi.fn(async (_u: string) => {}),
  };
  const clip = {
    writeText: vi.fn(async (_t: string) => {}),
    readText: vi.fn(async () => 'pasted text'),
  };
  beforeEach(() => {
    vi.stubGlobal('ResizeObserver', FakeRO);
    Object.values(clip).forEach((m) => m.mockClear());
    term.parser.registerOscHandler.mockClear();
    term.paste.mockClear();
    queryDisposed.mockClear();
    api.paneColors.mockReset().mockImplementation(async () => {});
    term.hasSelection.mockReturnValue(false);
    term.getSelection.mockReturnValue('');
    Object.values(api).forEach((m) => m.mockClear());
    term.onData.mockClear();
    term.focus.mockClear();
    term.attachCustomKeyEventHandler.mockClear();
    api.attachPane.mockImplementation(async () => ({ gen: 5, native: true }));
    TestBed.configureTestingModule({
      providers: [
        { provide: HmuxApi, useValue: api },
        { provide: PaneClipboard, useValue: clip },
      ],
    });
  });

  function make() {
    const f = TestBed.createComponent(TerminalPaneComponent);
    f.componentRef.setInput('agentId', 'a1');
    f.detectChanges();
    return f;
  }

  it('watches_for_the_alternate_screen_before_attaching', () => {
    term.buffer.onBufferChange.mockClear();
    const f = make();
    expect(term.buffer.onBufferChange).toHaveBeenCalledTimes(1);
    f.destroy();
  });

  it('inactive_pane_neither_focuses_nor_reports_focus_on_creation', () => {
    const ta = document.createElement('textarea');
    (term as { textarea: unknown }).textarea = ta;
    try {
      const f = TestBed.createComponent(TerminalPaneComponent);
      f.componentRef.setInput('agentId', 'a1');
      f.componentRef.setInput('active', false);
      f.detectChanges();
      expect(term.focus).not.toHaveBeenCalled();
      expect(api.setFocusedAgent).not.toHaveBeenCalled();
      ta.dispatchEvent(new Event('focus'));
      expect(api.setFocusedAgent).not.toHaveBeenCalled();
      f.destroy();
    } finally {
      (term as { textarea: unknown }).textarea = undefined;
    }
  });

  it('pane_becoming_active_takes_keyboard_focus_and_reports_it', () => {
    const f = TestBed.createComponent(TerminalPaneComponent);
    f.componentRef.setInput('agentId', 'a1');
    f.componentRef.setInput('active', false);
    f.detectChanges();
    f.componentRef.setInput('active', true);
    f.detectChanges();
    expect(term.focus).toHaveBeenCalled();
    expect(api.setFocusedAgent).toHaveBeenCalledWith('a1');
    f.destroy();
  });

  it('active_pane_focuses_and_reports_on_creation', () => {
    const f = make();
    expect(term.focus).toHaveBeenCalled();
    expect(api.setFocusedAgent).toHaveBeenCalledWith('a1');
    f.destroy();
  });

  it('shows_this_tabs_board_confirms_over_the_terminal', async () => {
    const f = make();
    const el = f.nativeElement as HTMLElement;
    expect(el.querySelector('hmx-board-confirm-card')).toBeNull();
    const svc = TestBed.inject(BoardConfirmService);
    const c = (id: number, agentId: string) => ({ id, agentId, workspaceId: 'w1', ticketId: id, ticketTitle: 'T', action: 'start' as const, expiresMs: 0 });
    svc.all.set([c(4, 'a1'), c(5, 'someone-else')]);
    f.detectChanges();
    const cards = el.querySelectorAll('hmx-board-confirm-stack hmx-board-confirm-card');
    expect(cards.length).toBe(1);
    expect(cards[0].textContent).toContain('Claude wants to start T-4');
    f.destroy();
  });

  it('terminal_stacks_board_confirms_then_rule_cards', async () => {
    let onChange: (e: AboutYouDto) => void = () => {};
    TestBed.overrideProvider(HmuxApi, {
      useValue: {
        ...api,
        aboutYou: () => new Promise<AboutYouDto>(() => {}),
        onAboutYouChanged: (cb: (e: AboutYouDto) => void) => ((onChange = cb), Promise.resolve(() => {})),
      },
    });
    const f = make();
    const el = f.nativeElement as HTMLElement;
    const rule = (id: number, agentId: string) => ({ id, agentId, text: `Rule ${id}` });
    onChange({ available: true, writable: true, enabled: true, max: 30, rules: [], suggestions: [rule(1, 'a1'), rule(2, 'other')] });
    f.detectChanges();
    expect(el.querySelector('hmx-board-confirm-stack hmx-rule-suggestions')!.textContent).toContain('1 suggested rule');
    TestBed.inject(BoardConfirmService).all.set([{ id: 4, agentId: 'a1', workspaceId: 'w1', ticketId: 4, ticketTitle: 'T', action: 'start', expiresMs: 0 }]);
    f.detectChanges();
    const cards = Array.from(el.querySelectorAll('hmx-board-confirm-card, hmx-rule-suggestions'));
    expect(cards.map((c) => c.tagName.toLowerCase())).toEqual(['hmx-board-confirm-card', 'hmx-rule-suggestions']);
    expect(el.querySelector('.stack')!.getAttribute('aria-label')).toBe("Claude's requests");
    f.destroy();
  });

  it('opens_web_links_on_cmd_click_only', () => {
    term.loadAddon.mockClear();
    const f = make();
    const addon = term.loadAddon.mock.calls.map((c) => c[0]).find((a) => a && 'handler' in a) as {
      handler: (e: MouseEvent, uri: string) => void;
    };
    expect(addon).toBeTruthy();
    addon.handler(new MouseEvent('mouseup'), 'https://example.com');
    expect(api.openUrl).not.toHaveBeenCalled();
    addon.handler(new MouseEvent('mouseup', { metaKey: true }), 'https://example.com');
    expect(api.openUrl).toHaveBeenCalledWith('https://example.com');
    f.destroy();
  });

  it('opens_osc8_hyperlinks_on_cmd_click_and_only_web_or_mail', () => {
    const f = make();
    const handler = (term.options as { linkHandler: { activate: (e: MouseEvent, uri: string) => void } }).linkHandler;
    expect(handler).toBeTruthy();
    handler.activate(new MouseEvent('mouseup', { metaKey: true }), 'file:///etc/passwd');
    handler.activate(new MouseEvent('mouseup'), 'https://a.example');
    expect(api.openUrl).not.toHaveBeenCalled();
    handler.activate(new MouseEvent('mouseup', { metaKey: true }), 'https://a.example');
    expect(api.openUrl).toHaveBeenCalledWith('https://a.example');
    f.destroy();
  });

  it('shows_connecting_until_the_first_output_arrives', async () => {
    let onData: (b: Uint8Array) => void = () => {};
    let attached: (a: Attached) => void = () => {};
    api.attachPane.mockImplementation(((...a: unknown[]) => {
      onData = a[3] as (b: Uint8Array) => void;
      return new Promise<Attached>((res) => (attached = res));
    }) as never);
    const f = make();
    const el = f.nativeElement as HTMLElement;
    expect(el.querySelector('.loading')?.textContent).toContain('Connecting');
    onData(new Uint8Array([104]));
    f.detectChanges();
    expect(el.querySelector('.loading')).toBeNull();
    attached({ gen: 5, native: true });
    f.destroy();
  });

  it('clears_connecting_when_the_attach_fails_and_shows_the_error', async () => {
    api.attachPane.mockImplementation((async () => {
      throw new Error('no such agent');
    }) as never);
    const f = make();
    await Promise.resolve();
    await Promise.resolve();
    f.detectChanges();
    const el = f.nativeElement as HTMLElement;
    expect(el.querySelector('.loading')).toBeNull();
    expect(el.querySelector('.error')?.textContent).toContain('no such agent');
  });

  it('clears_connecting_shortly_after_attach_even_if_the_pane_prints_nothing', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    try {
      const f = make();
      await Promise.resolve();
      await Promise.resolve();
      f.detectChanges();
      const el = f.nativeElement as HTMLElement;
      expect(el.querySelector('.loading')).not.toBeNull();
      vi.advanceTimersByTime(1500);
      f.detectChanges();
      expect(el.querySelector('.loading')).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it('reports_the_agent_as_connecting_until_output_and_clears_it_on_destroy', async () => {
    let onData: (b: Uint8Array) => void = () => {};
    api.attachPane.mockImplementation(((...a: unknown[]) => {
      onData = a[3] as (b: Uint8Array) => void;
      return new Promise<Attached>(() => {});
    }) as never);
    const loading = TestBed.inject(PaneLoading);
    const f = make();
    expect(loading.ids().has('a1')).toBe(true);
    onData(new Uint8Array([104]));
    expect(loading.ids().has('a1')).toBe(false);

    TestBed.resetTestingModule();
    TestBed.configureTestingModule({
      providers: [
        { provide: HmuxApi, useValue: api },
        { provide: PaneClipboard, useValue: clip },
      ],
    });
    const loading2 = TestBed.inject(PaneLoading);
    const g = make();
    expect(loading2.ids().has('a1')).toBe(true);
    g.destroy();
    expect(loading2.ids().has('a1')).toBe(false);
    void f;
  });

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
      expect(TERMINAL_THEME[k], k).toMatch(/^(#[0-9a-f]{6}|rgba\()/i);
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

  it('font_is_jetbrains_mono_at_line_height_1', () => {
    make();
    expect((term.options as { fontFamily: string }).fontFamily).toMatch(/^"JetBrains Mono", ui-monospace/);
    expect((term.options as { lineHeight: number }).lineHeight).toBe(1);
  });

  it('passes_theme_to_terminal', () => {
    make();
    expect((term.options as { theme?: unknown }).theme).toBe(TERMINAL_THEMES.dark);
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
    expect(api.attachPane).toHaveBeenCalledWith('a1', 100, 30, expect.any(Function), expect.any(Function));
  });

  it('stops_wanting_its_attach_once_destroyed', () => {
    const f = make();
    const wanted = api.attachPane.mock.lastCall![4] as () => boolean;
    expect(wanted()).toBe(true);
    f.destroy();
    expect(wanted()).toBe(false);
  });

  it('shows_why_its_terminal_was_refused', async () => {
    const f = make();
    await new Promise((r) => setTimeout(r));
    const exit = api.onPaneExited.mock.lastCall![0] as (e: unknown) => void;
    exit({ agentId: 'a1', message: 'unknown agent a1' });
    f.detectChanges();
    expect(f.nativeElement.textContent).toContain('[could not attach: unknown agent a1]');
    expect(f.nativeElement.textContent).not.toContain('[session ended]');
  });

  it('detaches_its_own_attach_generation_on_destroy', async () => {
    const f = make();
    await new Promise((r) => setTimeout(r));
    f.destroy();
    expect(api.detachPane).toHaveBeenCalledWith('a1', 5);
    expect(term.dispose).toHaveBeenCalled();
  });

  it('destroyed_before_attach_resolves_detaches_once_it_does', async () => {
    let resolve!: (a: Attached) => void;
    api.attachPane.mockImplementation(() => new Promise<Attached>((r) => (resolve = r)));
    const f = make();
    f.destroy();
    expect(api.detachPane).not.toHaveBeenCalled();
    resolve({ gen: 9, native: true });
    await new Promise((r) => setTimeout(r));
    expect(api.detachPane).toHaveBeenCalledWith('a1', 9);
  });

  it('restart_remount_replaced_pane_detaches_only_its_old_generation', async () => {
    // Old pane (gen 5) and its replacement (gen 6) for the same agent: the
    // old pane's detach names gen 5, which the backend ignores once gen 6
    // is attached, whatever order the IPC calls arrive in.
    const old = make();
    await new Promise((r) => setTimeout(r));
    api.attachPane.mockImplementation(async () => ({ gen: 6, native: true }));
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

  it('a_pane_built_anew_leaves_the_keyboard_in_a_field_outside_it', () => {
    const field = document.body.appendChild(document.createElement('input'));
    const mount = (id: string) => {
      const f = TestBed.createComponent(TerminalPaneComponent);
      f.componentRef.setInput('agentId', id);
      f.detectChanges();
      return f;
    };
    const old = mount('a1');
    old.destroy();
    field.focus();
    term.focus.mockClear();
    const again = mount('a1');
    expect(term.focus).not.toHaveBeenCalled();
    again.destroy();
    mount('a2').destroy();
    expect(term.focus).toHaveBeenCalled();
    field.remove();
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

  it('opens_with_the_theme_inputs_palette', () => {
    const f = TestBed.createComponent(TerminalPaneComponent);
    f.componentRef.setInput('agentId', 'a1');
    f.componentRef.setInput('theme', 'nord');
    f.detectChanges();
    expect((term.options as { theme?: unknown }).theme).toBe(TERMINAL_THEMES.nord);
  });

  it('keeps_history_itself_when_the_stream_is_native', async () => {
    const f = make();
    await f.whenStable();
    expect((term.options as { scrollback: number }).scrollback).toBe(10_000);
    expect(queryDisposed).not.toHaveBeenCalled();
    f.destroy();
  });

  it('sends_old_style_mouse_reports_as_bytes', () => {
    const f = make();
    const report = '\x1b[M`\xb0!';
    (term.onBinary.mock.calls.at(-1)![0] as (d: string) => void)(report);
    expect(api.writePane).toHaveBeenCalledWith('a1', report, true);
    f.destroy();
  });

  it('falls_back_when_the_stream_is_classic', async () => {
    api.attachPane.mockImplementation(async () => ({ gen: 5, native: false }));
    const f = make();
    await f.whenStable();
    expect((term.options as { scrollback: number }).scrollback).toBe(0);
    expect(queryDisposed).toHaveBeenCalled();
    expect(api.paneColors).not.toHaveBeenCalled();
    f.destroy();
  });

  it('sends_theme_colours_on_attach_and_theme_change', async () => {
    // An older daemon does not know the call.
    api.paneColors.mockRejectedValue(new Error('unknown method'));
    const f = make();
    await f.whenStable();
    const { foreground, background } = TERMINAL_THEMES.dark;
    expect(api.paneColors.mock.calls).toEqual([['a1', foreground, background]]);
    f.componentRef.setInput('theme', 'light');
    f.detectChanges();
    expect(api.paneColors.mock.calls.at(-1)).toEqual(['a1', TERMINAL_THEMES.light.foreground, TERMINAL_THEMES.light.background]);
    await f.whenStable();
    expect(f.componentInstance.error()).toBeNull();
    f.destroy();
  });

  it('switching_theme_updates_a_live_terminal_without_reattach_or_resize', async () => {
    const f = make();
    await f.whenStable();
    api.attachPane.mockClear();
    api.resizePane.mockClear();
    f.componentRef.setInput('theme', 'light');
    f.detectChanges();
    await f.whenStable();
    expect((term.options as { theme?: unknown }).theme).toBe(TERMINAL_THEMES.light);
    expect(api.attachPane).not.toHaveBeenCalled();
    expect(api.resizePane).not.toHaveBeenCalled();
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
    expect(key('KeyS', { metaKey: true })).toBe(true);
    expect(key('KeyT', { metaKey: true })).toBe(false);
    expect(key('KeyT', { metaKey: true, shiftKey: true })).toBe(false);
    expect(key('KeyT')).toBe(true);
    expect(key('KeyA')).toBe(true);
    expect(key('Digit1')).toBe(true);
  });

  function keyHandler() {
    return term.attachCustomKeyEventHandler.mock.calls.at(-1)![0] as (e: KeyboardEvent) => boolean;
  }
  const flush = () => new Promise((r) => setTimeout(r));

  it('ctrl_backspace_deletes_a_word_back_via_ctrl_w', () => {
    make();
    term.input.mockClear();
    const ev = new KeyboardEvent('keydown', { key: 'Backspace', ctrlKey: true, cancelable: true });
    expect(keyHandler()(ev)).toBe(false);
    expect(ev.defaultPrevented).toBe(true);
    expect(term.input).toHaveBeenCalledWith('\x17', true);
    // plain Backspace is left to xterm
    term.input.mockClear();
    expect(keyHandler()(new KeyboardEvent('keydown', { key: 'Backspace' }))).toBe(true);
    expect(term.input).not.toHaveBeenCalled();
  });

  it('option_left_right_move_by_word_like_terminal_app', () => {
    make();
    for (const [key, seq] of [['ArrowLeft', '\x1bb'], ['ArrowRight', '\x1bf']] as const) {
      term.input.mockClear();
      const ev = new KeyboardEvent('keydown', { key, altKey: true, cancelable: true });
      expect(keyHandler()(ev)).toBe(false);
      expect(ev.defaultPrevented).toBe(true);
      expect(term.input).toHaveBeenCalledWith(seq, true);
    }
  });

  it('other_arrow_combinations_are_left_to_xterm', () => {
    make();
    term.input.mockClear();
    const mods = [{}, { altKey: true, shiftKey: true }, { altKey: true, ctrlKey: true }, { altKey: true, metaKey: true }, { ctrlKey: true }];
    for (const m of mods) {
      expect(keyHandler()(new KeyboardEvent('keydown', { key: 'ArrowLeft', ...m }))).toBe(true);
    }
    // key-up of the word-move combo is swallowed too, so xterm never echoes it
    const up = new KeyboardEvent('keyup', { key: 'ArrowLeft', altKey: true });
    expect(keyHandler()(up)).toBe(false);
    expect(term.input).not.toHaveBeenCalled();
  });

  it('option_click_forces_native_selection', () => {
    make();
    expect((term.options as { macOptionClickForcesSelection: boolean }).macOptionClickForcesSelection).toBe(true);
  });

  it('cmd_c_copies_native_selection_and_flashes_copied', async () => {
    const f = make();
    term.hasSelection.mockReturnValue(true);
    term.getSelection.mockReturnValue('selected words');
    const ev = new KeyboardEvent('keydown', { key: 'c', metaKey: true, cancelable: true });
    expect(keyHandler()(ev)).toBe(false);
    expect(ev.defaultPrevented).toBe(true);
    expect(clip.writeText).toHaveBeenCalledWith('selected words');
    await flush();
    f.detectChanges();
    expect((f.nativeElement as HTMLElement).querySelector('.copied')?.textContent).toBe('Copied');
    f.destroy();
  });

  it('cmd_c_with_a_page_text_selection_passes_through_to_the_native_copy', () => {
    make();
    const p = document.createElement('p');
    p.textContent = 'some page text';
    document.body.appendChild(p);
    const range = document.createRange();
    range.selectNodeContents(p);
    window.getSelection()!.removeAllRanges();
    window.getSelection()!.addRange(range);
    const ev = new KeyboardEvent('keydown', { key: 'c', metaKey: true, cancelable: true });
    expect(keyHandler()(ev)).toBe(true);
    expect(ev.defaultPrevented).toBe(false);
    expect(clip.writeText).not.toHaveBeenCalled();
    window.getSelection()!.removeAllRanges();
    p.remove();
  });

  it('cmd_c_with_nothing_selected_anywhere_is_swallowed_so_macos_does_not_beep', () => {
    // No xterm selection (e.g. a tmux mouse selection, already copied through
    // OSC 52) and no page selection: the native Copy menu item is disabled,
    // so an unhandled key would make macOS play the error beep.
    make();
    window.getSelection()!.removeAllRanges();
    for (const type of ['keydown', 'keyup'] as const) {
      const ev = new KeyboardEvent(type, { key: 'c', metaKey: true, cancelable: true });
      expect(keyHandler()(ev), type).toBe(false);
      expect(ev.defaultPrevented, type).toBe(type === 'keydown');
    }
    expect(clip.writeText).not.toHaveBeenCalled();
  });

  it('cmd_c_with_a_modifier_is_left_alone', () => {
    make();
    window.getSelection()!.removeAllRanges();
    const ev = new KeyboardEvent('keydown', { key: 'c', metaKey: true, shiftKey: true, cancelable: true });
    keyHandler()(ev);
    expect(ev.defaultPrevented).toBe(false);
  });

  it('cmd_v_pastes_clipboard_through_xterm_paste_once', async () => {
    const f = make();
    const down = new KeyboardEvent('keydown', { key: 'v', metaKey: true, cancelable: true });
    expect(keyHandler()(down)).toBe(false);
    expect(down.defaultPrevented).toBe(true);
    // keypress/keyup for the same chord are swallowed without a 2nd paste.
    expect(keyHandler()(new KeyboardEvent('keyup', { key: 'v', metaKey: true }))).toBe(false);
    await flush();
    expect(clip.readText).toHaveBeenCalledTimes(1);
    expect(term.paste).toHaveBeenCalledTimes(1);
    expect(term.paste).toHaveBeenCalledWith('pasted text');
    // A menu paste event for the same keystroke is dropped (no double paste).
    const host = (f.nativeElement as HTMLElement).querySelector('.host')!;
    const inner = document.createElement('textarea');
    host.appendChild(inner);
    const seen = vi.fn();
    inner.addEventListener('paste', seen);
    const pe = new Event('paste', { bubbles: true, cancelable: true });
    inner.dispatchEvent(pe);
    expect(seen).not.toHaveBeenCalled();
    expect(pe.defaultPrevented).toBe(true);
    f.destroy();
  });

  it('menu_paste_without_cmd_v_reaches_xterm', () => {
    const f = make();
    const host = (f.nativeElement as HTMLElement).querySelector('.host')!;
    const inner = document.createElement('textarea');
    host.appendChild(inner);
    const seen = vi.fn();
    inner.addEventListener('paste', seen);
    inner.dispatchEvent(new Event('paste', { bubbles: true, cancelable: true }));
    expect(seen).toHaveBeenCalled();
    f.destroy();
  });

  it('cmd_v_with_empty_clipboard_pastes_nothing', async () => {
    clip.readText.mockResolvedValueOnce('');
    make();
    keyHandler()(new KeyboardEvent('keydown', { key: 'v', metaKey: true, cancelable: true }));
    await flush();
    expect(term.paste).not.toHaveBeenCalled();
  });

  it('osc52_copies_to_clipboard_and_refuses_reads', () => {
    make();
    expect(term.parser.registerOscHandler).toHaveBeenCalledWith(52, expect.any(Function));
    const h = term.parser.registerOscHandler.mock.calls.find((c) => c[0] === 52)![1] as (d: string) => boolean;
    expect(h(';SEVMTE9fQ0xJUF8xMjM=')).toBe(true);
    expect(clip.writeText).toHaveBeenCalledWith('HELLO_CLIP_123');
    clip.writeText.mockClear();
    expect(h('c;?')).toBe(true);
    expect(clip.writeText).not.toHaveBeenCalled();
    expect(api.writePane).not.toHaveBeenCalled();
  });

  describe('dictation', () => {
    const alt = (type: 'keydown' | 'keyup', o: KeyboardEventInit = {}) =>
      new KeyboardEvent(type, { code: 'Space', key: ' ', altKey: true, cancelable: true, ...o });

    async function rig(voiceOk = true) {
      const v = await fakeVoice();
      TestBed.overrideProvider(VoiceService, { useValue: v.voice });
      const f = TestBed.createComponent(TerminalPaneComponent);
      f.componentRef.setInput('agentId', 'a1');
      f.componentRef.setInput('voice', voiceOk);
      f.detectChanges();
      return { f, ...v, el: f.nativeElement as HTMLElement };
    }

    it('⌥Space in an eligible terminal starts a pane session and xterm never sees the key', async () => {
      const { voice } = await rig();
      const down = alt('keydown');
      expect(keyHandler()(down)).toBe(false);
      expect(down.defaultPrevented).toBe(true);
      expect(voice.ownerId()).toBe('a1');
      expect(voice.target()).toBe('pane');
    });

    it('a Claude Code terminal keeps ⌥Space for itself', async () => {
      const { voice } = await rig(false);
      expect(keyHandler()(alt('keydown'))).toBe(true);
      expect(voice.phase()).toBe('idle');
    });

    it('repeats are swallowed; release stops', async () => {
      const { api } = await rig();
      keyHandler()(alt('keydown'));
      expect(keyHandler()(alt('keydown', { repeat: true }))).toBe(false);
      await Promise.resolve();
      expect(keyHandler()(alt('keyup', { altKey: false }))).toBe(false);
      expect(api.calls).toEqual(['start', 'stop']);
    });

    it('shows live text in the bar, settled and still-changing apart, and types partials live', async () => {
      const { f, api, el } = await rig();
      keyHandler()(alt('keydown'));
      await Promise.resolve();
      api.emit({ t: 'text', settled: 'refactor the parser', volatile: 'to return' });
      f.detectChanges();
      expect(el.querySelector('hmx-voice-bar .settled')!.textContent).toBe('refactor the parser');
      expect(el.querySelector('hmx-voice-bar .volatile')!.textContent!.trim()).toBe('to return');
      await flush();
      expect(api.writes).toEqual([['a1', 'refactor the parser to return']]);
    });

    it('final goes to owner pane after tab switch', async () => {
      const { f, api, voice } = await rig();
      keyHandler()(alt('keydown'));
      await Promise.resolve();
      vi.useFakeTimers({ toFake: ['Date'] });
      vi.setSystemTime(Date.now() + 1000);
      api.emit({ t: 'text', settled: 'ls the dir', volatile: '' });
      f.componentRef.setInput('active', false);
      f.detectChanges();
      expect(voice.phase()).toBe('stopping');
      f.destroy();
      api.emit({ t: 'ended' });
      vi.useRealTimers();
      await flush();
      expect(api.writes).toEqual([['a1', 'ls the dir']]);
    });

    it('Esc cancels and erases what was typed', async () => {
      const { api } = await rig();
      keyHandler()(alt('keydown'));
      await Promise.resolve();
      api.emit({ t: 'text', settled: 'oops', volatile: '' });
      expect(keyHandler()(new KeyboardEvent('keydown', { key: 'Escape', cancelable: true }))).toBe(false);
      api.emit({ t: 'ended' });
      await flush();
      expect(api.calls).toContain('cancel');
      expect(api.writes).toEqual([['a1', 'oops'], ['a1', '\x7f\x7f\x7f\x7f']]);
    });

    async function recording() {
      const r = await rig();
      keyHandler()(alt('keydown'));
      await Promise.resolve();
      const say = async (volatile: string) => {
        r.api.emit({ t: 'text', settled: '', volatile });
        await flush();
      };
      const sent = () => r.api.writes.map((w) => w[1]);
      await say('ls');
      return { ...r, say, sent };
    }

    it('a typed key mid-dictation detaches and still reaches the terminal', async () => {
      const { say, sent } = await recording();
      expect(keyHandler()(new KeyboardEvent('keydown', { key: 'x', code: 'KeyX', cancelable: true }))).toBe(true);
      await say('ls -a');
      expect(sent()).toEqual(['ls']);
    });

    for (const type of ['paste', 'mousedown']) {
      it(`${type} in the pane detaches`, async () => {
        const { el, say, sent } = await recording();
        el.querySelector('.host')!.dispatchEvent(new Event(type, { bubbles: true, cancelable: true }));
        await say('ls -a');
        expect(sent()).toEqual(['ls']);
      });
    }

    it('modifier keydowns do not detach', async () => {
      const { say, sent } = await recording();
      for (const key of ['Alt', 'Shift', 'Meta', 'Control']) keyHandler()(new KeyboardEvent('keydown', { key }));
      await say('ls -a');
      expect(sent()).toEqual(['ls', ' -a']);
    });

    it('a repeating Space after ⌥ is released is swallowed and does not detach', async () => {
      const { say, sent } = await recording();
      expect(keyHandler()(alt('keydown', { altKey: false, repeat: true }))).toBe(false);
      await say('ls -a');
      expect(sent()).toEqual(['ls', ' -a']);
    });

    it('a Space held past the end of the session types nothing until released', async () => {
      const { api } = await recording();
      keyHandler()(alt('keyup', { altKey: false, code: 'AltLeft', key: 'Alt' }));
      api.emit({ t: 'ended' });
      expect(keyHandler()(alt('keydown', { altKey: false, repeat: true }))).toBe(false);
      keyHandler()(alt('keyup', { altKey: false }));
      expect(keyHandler()(alt('keydown', { altKey: false }))).toBe(true);
    });

    for (const [name, key] of [['⌘1', '1'], ['⌘F', 'f'], ['⌘C', 'c']]) {
      it(`${name} is not typing and does not detach`, async () => {
        const { say, sent } = await recording();
        keyHandler()(new KeyboardEvent('keydown', { key, code: key === '1' ? 'Digit1' : 'Key' + key.toUpperCase(), metaKey: true, cancelable: true }));
        await say('ls -a');
        expect(sent()).toEqual(['ls', ' -a']);
      });
    }

    it('no bar when nothing is recording', async () => {
      const { el } = await rig();
      expect(el.querySelector('hmx-voice-bar')).toBeNull();
    });
  });
});
