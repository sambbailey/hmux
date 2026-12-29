import { TestBed } from '@angular/core/testing';
import { HmuxApi } from './api.service';
import { RestartWait, restartLabel } from './restart-wait';

function setup(over: Record<string, unknown> = {}) {
  let onWait: (e: { agentId: string }) => void = () => {};
  let onSync = () => {};
  const api = {
    acpRestartWhenDone: vi.fn().mockResolvedValue(true),
    acpRestartWaits: vi.fn().mockResolvedValue(true),
    onAcpRestartWait: vi.fn((cb: typeof onWait) => ((onWait = cb), Promise.resolve(() => {}))),
    onResync: vi.fn((cb: () => void) => ((onSync = cb), Promise.resolve(() => {}))),
    ...over,
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  return { api, wait: TestBed.inject(RestartWait), push: (agentId: string) => onWait({ agentId }), resync: () => onSync() };
}
const settle = () => new Promise((r) => setTimeout(r));

describe('RestartWait', () => {
  it('says what the restart waits for', () => {
    expect(restartLabel('Claude', true, 0)).toBe('Restarts when Claude finishes');
    expect(restartLabel('Claude', false, 1)).toBe('Restarts when 1 background task finishes');
    expect(restartLabel('Claude', false, 2)).toBe('Restarts when 2 background tasks finish');
    expect(restartLabel('Codex', true, 1)).toBe('Restarts when Codex and 1 background task finish');
    expect(restartLabel('Claude', false, 0)).toBe('Restarts when Claude finishes');
  });

  it('follows the server: a change is asked for again', async () => {
    const t = setup();
    await settle();
    t.push('a1');
    await settle();
    expect(t.wait.waits('a1')).toBe(true);
    expect(t.wait.waits('a2')).toBe(false);
    t.api.acpRestartWaits.mockResolvedValue(false);
    t.push('a1');
    await settle();
    expect(t.wait.waits('a1')).toBe(false);
  });

  it('a server that restarted has forgotten the wait: asked again after a resync', async () => {
    const t = setup();
    await settle();
    t.push('a1');
    await settle();
    t.api.acpRestartWaits.mockResolvedValue(false);
    t.resync();
    await settle();
    expect(t.wait.waits('a1')).toBe(false);
  });

  it('an older server that cannot wait restarts at once, any other failure does not', async () => {
    const old = setup({ acpRestartWhenDone: vi.fn().mockRejectedValue(new Error('no such method: acp_restart_when_done')) });
    expect(await old.wait.begin('a1')).toBe(false);
    TestBed.resetTestingModule();
    const down = setup({ acpRestartWhenDone: vi.fn().mockRejectedValue(new Error('not connected')) });
    await expect(down.wait.begin('a1')).rejects.toThrow('not connected');
  });
});
