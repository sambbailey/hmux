import { TestBed } from '@angular/core/testing';
import { addedAgents, AgentSetupService, agentOfKind } from './agent-setup.service';
import { AgentSetupDto, HmuxApi } from './api.service';
import { DEFAULT_SETTINGS } from './settings';

describe('addedAgents', () => {
  it('is every agent until the list is known', () => {
    expect(addedAgents(null)).toEqual(['claude', 'codex', 'grok']);
    expect(addedAgents(DEFAULT_SETTINGS)).toEqual(['claude', 'codex', 'grok']);
  });
  it('is the saved list, in the usual order', () => {
    expect(addedAgents({ ...DEFAULT_SETTINGS, agents: [] })).toEqual([]);
    expect(addedAgents({ ...DEFAULT_SETTINGS, agents: ['grok', 'claude'] })).toEqual(['claude', 'grok']);
  });
});

describe('agentOfKind', () => {
  it('maps every kind of new tab', () => {
    expect((['acp', 'claude', 'codex', 'grok', 'shell'] as const).map(agentOfKind)).toEqual(['claude', 'claude', 'codex', 'grok', null]);
  });
});

describe('AgentSetupService', () => {
  const list = (codex: Partial<AgentSetupDto>): AgentSetupDto[] => [
    { id: 'claude', added: true, state: 'ready' },
    { id: 'codex', added: false, state: 'found', ...codex } as AgentSetupDto,
    { id: 'grok', added: false, state: 'not_found' },
  ];
  let changed: (e: AgentSetupDto[]) => void;

  function setup(look?: () => Promise<AgentSetupDto[]>) {
    const api = {
      agentsSetup: vi.fn(look ?? (async () => list({}))),
      agentAdd: vi.fn(async () => list({ state: 'signed_out' })),
      agentInstall: vi.fn(async (): Promise<void> => undefined),
      agentInstallCancel: vi.fn(async () => undefined),
      agentRemove: vi.fn(async () => list({})),
      onAgentsSetup: vi.fn(async (cb: typeof changed) => ((changed = cb), () => undefined)),
    };
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
    return { api, s: TestBed.inject(AgentSetupService) };
  }
  const settle = () => new Promise((r) => setTimeout(r));
  const focus = () => window.dispatchEvent(new Event('focus'));
  const codex = (s: AgentSetupService) => s.agents().find((a) => a.id === 'codex')?.state;

  describe('soon after launch', () => {
    beforeEach(() => vi.useFakeTimers());
    afterEach(() => vi.useRealTimers());

    it('looks once by itself, so Agents opens filled in', async () => {
      const { api, s } = setup();
      expect(api.agentsSetup).not.toHaveBeenCalled();
      await vi.advanceTimersByTimeAsync(5_000);
      expect(codex(s)).toBe('found');
      await vi.advanceTimersByTimeAsync(600_000);
      expect(api.agentsSetup).toHaveBeenCalledTimes(1);
    });

    it('does not look again if Agents was opened first', async () => {
      const { api, s } = setup();
      s.watch();
      await vi.advanceTimersByTimeAsync(5_000);
      expect(api.agentsSetup).toHaveBeenCalledTimes(1);
    });
  });

  it('an added agent that is signed out is not asked about on every window focus', async () => {
    const { api, s } = setup(async () => list({ added: true, state: 'signed_out' }));
    await s.refresh();
    focus();
    expect(api.agentsSetup).toHaveBeenCalledTimes(1);
  });

  it('looks when watched and on every window focus, until released', async () => {
    const { api, s } = setup();
    focus();
    expect(api.agentsSetup).not.toHaveBeenCalled();
    const release = s.watch();
    await settle();
    expect(codex(s)).toBe('found');
    focus();
    expect(api.agentsSetup).toHaveBeenCalledTimes(2);
    release();
    await settle();
    focus();
    expect(api.agentsSetup).toHaveBeenCalledTimes(2);
  });

  it('keeps looking on focus while an added agent waits for its sign-in', async () => {
    const { api, s } = setup();
    await s.add('codex');
    expect(codex(s)).toBe('signed_out');
    api.agentsSetup.mockResolvedValue(list({ added: true, state: 'ready' }));
    focus();
    await settle();
    expect(codex(s)).toBe('ready');
    focus();
    s.refreshIfPending();
    expect(api.agentsSetup).toHaveBeenCalledTimes(1);
  });

  it('takes the states the backend sends', async () => {
    const { s } = setup();
    await settle();
    changed(list({ state: 'installing' }));
    expect(codex(s)).toBe('installing');
  });

  it('shows an install at once, and its refusal', async () => {
    const { api, s } = setup();
    await s.refresh();
    const done = s.install('codex');
    expect(codex(s)).toBe('installing');
    await done;
    expect(api.agentInstall).toHaveBeenCalledWith('codex');
    await s.refresh();
    api.agentInstall.mockRejectedValue('no');
    await expect(s.install('codex')).rejects.toBe('no');
    expect(codex(s)).toBe('found');
  });

  it('keeps the newest answer when two looks overlap', async () => {
    const answers: ((v: AgentSetupDto[]) => void)[] = [];
    const { s } = setup(() => new Promise((r) => answers.push(r)));
    const [a, b] = [s.refresh(), s.refresh()];
    answers[1](list({ state: 'ready' }));
    await b;
    answers[0](list({ state: 'not_found' }));
    await a;
    expect(codex(s)).toBe('ready');
  });

  it('keeps what it knew when a look fails', async () => {
    const { api, s } = setup();
    await s.refresh();
    api.agentsSetup.mockRejectedValue('gone');
    await s.refresh();
    expect(codex(s)).toBe('found');
  });
});

describe('Local', () => {
  it('is never offered before the saved list is known', () => {
    expect(addedAgents(null)).toEqual(['claude', 'codex', 'grok']);
    expect(addedAgents({ agents: ['local'] } as never)).toEqual(['local']);
  });
});
