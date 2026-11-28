import { vi } from 'vitest';

const term = vi.hoisted(() => ({
  loadAddon: vi.fn(),
  open: vi.fn(),
  write: vi.fn(),
  dispose: vi.fn(),
  onData: vi.fn(),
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
  };
  beforeEach(() => {
    vi.stubGlobal('ResizeObserver', FakeRO);
    Object.values(api).forEach((m) => m.mockClear());
    term.onData.mockClear();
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
});
