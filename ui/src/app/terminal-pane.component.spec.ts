import { vi } from 'vitest';

const term = vi.hoisted(() => ({
  loadAddon: vi.fn(),
  open: vi.fn(),
  write: vi.fn(),
  dispose: vi.fn(),
  onData: vi.fn(),
  focus: vi.fn(),
  cols: 100,
  rows: 30,
  textarea: undefined,
}));
vi.mock('@xterm/xterm', () => ({
  Terminal: class {
    constructor() {
      return term as any;
    }
  },
}));
vi.mock('@xterm/addon-fit', () => ({ FitAddon: class { fit() {} } }));
vi.mock('@xterm/addon-webgl', () => ({ WebglAddon: class {} }));

import { TestBed } from '@angular/core/testing';
import { AgmenApi } from './api.service';
import { TerminalPaneComponent } from './terminal-pane.component';

class FakeRO {
  observe() {}
  disconnect() {}
}

describe('TerminalPaneComponent', () => {
  const api = {
    attachPane: vi.fn(async (..._a: unknown[]) => {}),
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
    api.attachPane.mockImplementation(async () => {});
    TestBed.configureTestingModule({ providers: [{ provide: AgmenApi, useValue: api }] });
  });

  function make() {
    const f = TestBed.createComponent(TerminalPaneComponent);
    f.componentRef.setInput('agentId', 'a1');
    f.detectChanges();
    return f;
  }

  it('attaches_on_init', () => {
    make();
    expect(api.attachPane).toHaveBeenCalledWith('a1', 100, 30, expect.any(Function));
  });

  it('detaches_on_destroy', () => {
    const f = make();
    f.destroy();
    expect(api.detachPane).toHaveBeenCalledWith('a1');
    expect(term.dispose).toHaveBeenCalled();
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
});
