import { vi } from 'vitest';
import { TestBed } from '@angular/core/testing';
import { AgentId, AgentSetupDto, HmuxApi } from './api.service';
import { AgentSetupService } from './agent-setup.service';
import { AgentPageComponent, AgentsSettingsComponent } from './agents-settings.component';

type Row = Partial<AgentSetupDto>;
const list = (over: Partial<Record<AgentId, Row>> = {}): AgentSetupDto[] =>
  (['claude', 'codex', 'grok', 'local'] as const).map((id) => ({ id, added: false, state: 'not_found' as const, ...over[id] }));

function api(agents: AgentSetupDto[]) {
  return {
    agentsSetup: vi.fn(async () => agents),
    agentAdd: vi.fn(async (_id: AgentId) => agents),
    agentInstall: vi.fn(async (_id: AgentId): Promise<void> => undefined),
    agentInstallCancel: vi.fn(async (_id: AgentId): Promise<void> => undefined),
    agentRemove: vi.fn(async (_id: AgentId) => agents),
    openUrl: vi.fn(async (_url: string): Promise<void> => undefined),
    openOllama: vi.fn(async (): Promise<void> => undefined),
    onAgentsSetup: vi.fn(async () => () => {}),
  };
}

const text = (e: Element | null | undefined) => (e?.textContent ?? '').replace(/\s+/g, ' ').trim();

async function setup(over: Partial<Record<AgentId, Row>> = {}) {
  const a = api(list(over));
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: a }] });
  const service = TestBed.inject(AgentSetupService);
  await service.refresh();
  const f = TestBed.createComponent(AgentsSettingsComponent);
  const opened: AgentId[] = [];
  const signIns: AgentId[] = [];
  f.componentInstance.open.subscribe((id) => opened.push(id));
  f.componentInstance.signIn.subscribe((id) => signIns.push(id));
  f.detectChanges();
  const el: HTMLElement = f.nativeElement;
  const row = (id: AgentId) => el.querySelector<HTMLElement>(`[data-agent="${id}"]`)!;
  const act = (id: AgentId) => row(id).querySelector<HTMLButtonElement>('.act');
  const settle = async () => {
    await new Promise((r) => setTimeout(r));
    f.detectChanges();
  };
  return { f, el, api: a, service, row, act, opened, signIns, settle };
}

describe('AgentsSettingsComponent', () => {
  it.each<[string, Row, string, string | null, string]>([
    ['found', { state: 'found' }, 'Already on this Mac', 'Add', 'agentAdd'],
    ['not found', { state: 'not_found' }, 'Not on this Mac yet', 'Install', 'agentInstall'],
    ['installing', { state: 'installing' }, 'Installing…', 'Cancel', 'agentInstallCancel'],
    ['signed out', { state: 'signed_out' }, 'Installed. Sign in to finish', 'Sign in', ''],
    ['too old', { state: 'too_old', path: '/old/codex' }, 'Too old for hmux. Needs 0.166 or newer', 'Update', 'agentInstall'],
    ['failed', { state: 'failed', message: 'It stopped.', output: 'curl: no' }, 'It stopped.', 'Try again', 'agentInstall'],
    ['ready', { state: 'ready', added: true }, 'Ready', null, ''],
  ])('%s: its line and its button', async (_name, codex, line, label, method) => {
    const t = await setup({ codex });
    expect(text(t.row('codex').querySelector('.hmx-set-st'))).toBe(line);
    expect(t.act('codex')?.textContent?.trim() ?? null).toBe(label);
    if (!label) return;
    expect(t.act('codex')!.getAttribute('aria-label')).toBe(`${label} Codex`);
    t.act('codex')!.click();
    await t.settle();
    if (method) expect(t.api[method as 'agentAdd']).toHaveBeenCalledExactlyOnceWith('codex');
    else expect(t.signIns).toEqual(['codex']);
  });

  it('puts the added ones first, whatever their state, and the rest under Available', async () => {
    const { el } = await setup({ claude: { state: 'found' }, codex: { added: true, state: 'signed_out' }, grok: { added: true, state: 'ready' } });
    const groups = Array.from(el.querySelectorAll('.hmx-set-group')).map((g) => Array.from(g.querySelectorAll('[data-agent]')).map((r) => r.getAttribute('data-agent')));
    expect(groups).toEqual([['codex', 'grok'], ['claude', 'local']]);
    expect(text(el.querySelector('h3'))).toBe('Available');
  });

  it('leaves Available out once all four are added', async () => {
    const ready: Row = { added: true, state: 'ready' };
    const { el } = await setup({ claude: ready, codex: ready, grok: ready, local: ready });
    expect(el.querySelector('h3')).toBeNull();
  });

  it('says so when none is added', async () => {
    const { el } = await setup();
    expect(text(el.querySelector('.none'))).toBe('No agents yetAdd one below. Terminals work without any.');
  });

  it('opens the page of an added agent, also when it needs a sign-in', async () => {
    const { row, opened, act } = await setup({ codex: { added: true, state: 'signed_out' } });
    row('codex').querySelector<HTMLButtonElement>('button.hmx-set-open')!.click();
    expect(opened).toEqual(['codex']);
    expect(row('claude').querySelector('button.hmx-set-open')).toBeNull();
    expect(act('codex')!.textContent!.trim()).toBe('Sign in');
  });

  it('shows the installer output on demand', async () => {
    const { el, row, settle } = await setup({ grok: { state: 'failed', message: 'It stopped.', output: 'curl: (6) no host' } });
    expect(el.querySelector('pre')).toBeNull();
    const more = row('grok').querySelector<HTMLButtonElement>('.details')!;
    expect(more.textContent!.trim()).toBe('Show details');
    more.click();
    await settle();
    expect(row('grok').querySelector('pre')!.textContent).toBe('curl: (6) no host');
    expect(more.getAttribute('aria-expanded')).toBe('true');
  });

  it('names the site the installer comes from', async () => {
    const { act } = await setup();
    expect((['claude', 'codex', 'grok', 'local'] as const).map((id) => act(id)!.title)).toEqual([
      'Runs the installer from claude.ai',
      'Runs the installer from chatgpt.com',
      'Runs the installer from x.ai',
      'Runs the installer from opencode.ai',
    ]);
  });

  it('shows a refusal under its row', async () => {
    const { api, act, row, settle } = await setup();
    api.agentInstall.mockRejectedValue('Another install is running');
    act('grok')!.click();
    await settle();
    expect(text(row('grok').querySelector('[role=alert]'))).toBe('Another install is running');
  });

  it('lists the agents before the first look is done, without a button', async () => {
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { ...api([]), agentsSetup: () => new Promise(() => {}) } }] });
    const f = TestBed.createComponent(AgentsSettingsComponent);
    f.componentRef.setInput('added', ['claude']);
    f.detectChanges();
    const el: HTMLElement = f.nativeElement;
    expect(Array.from(el.querySelectorAll('.hmx-set-st')).map(text)).toEqual(['', '', '', ''])
    expect(el.querySelector('.hmx-spin')).toBeNull();
    expect(el.querySelector('.act')).toBeNull();
    expect(el.querySelectorAll('button.hmx-set-open').length).toBe(1);
  });
});

describe('AgentPageComponent', () => {
  async function page(id: AgentId, row: Row = { added: true, state: 'ready' }) {
    const a = api(list({ [id]: row }));
    TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: a }] });
    await TestBed.inject(AgentSetupService).refresh();
    const f = TestBed.createComponent(AgentPageComponent);
    f.componentRef.setInput('id', id);
    let backs = 0;
    f.componentInstance.back.subscribe(() => backs++);
    f.detectChanges();
    const el: HTMLElement = f.nativeElement;
    const click = async (sel: string) => {
      el.querySelector<HTMLButtonElement>(sel)!.click();
      await new Promise((r) => setTimeout(r));
      f.detectChanges();
    };
    return { el, api: a, click, backs: () => backs };
  }

  it('has the name, the state and a way back', async () => {
    const { el, click, backs } = await page('grok');
    expect(text(el.querySelector('h2'))).toBe('Grok Build');
    expect(text(el.querySelector('.hmx-set-st'))).toBe('Ready');
    expect(text(el.querySelector('.hmx-back'))).toBe('Agents');
    await click('.hmx-back');
    expect(backs()).toBe(1);
  });

  it('asks before removing, and Cancel changes nothing', async () => {
    const { el, api, click, backs } = await page('codex');
    await click('.remove');
    const dialog = el.querySelector('hmx-confirm-dialog')!;
    expect(text(dialog.querySelector('h2'))).toBe('Remove Codex from hmux?');
    expect(text(dialog.querySelector('.body'))).toBe(
      'It leaves the new-tab menu. Codex, its login and your settings stay on this Mac, so you can add it back. Open tabs keep running.',
    );
    await click('hmx-confirm-dialog .btn');
    expect(el.querySelector('hmx-confirm-dialog')).toBeNull();
    expect(api.agentRemove).not.toHaveBeenCalled();
    await click('.remove');
    await click('hmx-confirm-dialog .btn.danger');
    expect(api.agentRemove).toHaveBeenCalledExactlyOnceWith('codex');
    expect(backs()).toBe(1);
  });

  it('says that tickets keep starting when Claude goes', async () => {
    const { el, click } = await page('claude');
    await click('.remove');
    expect(text(el.querySelector('hmx-confirm-dialog .body'))).toContain('Scheduled tickets keep running until you turn them off.');
  });

  it('stays, with the reason, when removing fails', async () => {
    const { el, api, click, backs } = await page('codex');
    api.agentRemove.mockRejectedValue('disk full');
    await click('.remove');
    await click('hmx-confirm-dialog .btn.danger');
    expect(backs()).toBe(0);
    expect(text(el.querySelector('[role=alert]'))).toBe('Could not remove Codex: disk full');
  });
});

describe('Settings › Agents › Local', () => {
  const line = (row: HTMLElement) => text(row.querySelector('.hmx-set-st'));

  it.each<[AgentSetupDto['state'], string, string]>([
    ['not_found', 'Needs OpenCode', 'Install'],
    ['needs_ollama', 'Needs Ollama', 'Get Ollama'],
    ['ollama_stopped', 'Ollama isn’t running', 'Open Ollama'],
    ['no_model', 'No model yet. Get one in Ollama', 'Check again'],
    ['found', 'Already on this Mac', 'Add'],
  ])('%s says "%s" with %s', async (state, says, button) => {
    const t = await setup({ local: { state } });
    expect(line(t.row('local'))).toBe(says);
    expect(t.act('local')!.textContent!.trim()).toBe(button);
  });

  it('Get Ollama opens its site, Open Ollama starts it and looks again', async () => {
    const t = await setup({ local: { state: 'needs_ollama' } });
    t.act('local')!.click();
    await t.settle();
    expect(t.api.openUrl).toHaveBeenCalledWith('https://ollama.com/download');
  });

  it('Open Ollama', async () => {
    const t = await setup({ local: { state: 'ollama_stopped' } });
    const looks = t.api.agentsSetup.mock.calls.length;
    t.act('local')!.click();
    await t.settle();
    expect(t.api.openOllama).toHaveBeenCalled();
    expect(t.api.agentsSetup.mock.calls.length).toBeGreaterThan(looks);
  });

  it('looks again until the opened Ollama answers', async () => {
    const t = await setup({ local: { state: 'ollama_stopped' } });
    vi.useFakeTimers();
    try {
      t.act('local')!.click();
      await vi.advanceTimersByTimeAsync(1500);
      t.api.agentsSetup.mockResolvedValue(list({ local: { state: 'found' } }));
      await vi.advanceTimersByTimeAsync(1500);
      const looks = t.api.agentsSetup.mock.calls.length;
      await vi.advanceTimersByTimeAsync(20000);
      expect(t.api.agentsSetup.mock.calls.length).toBe(looks);
    } finally {
      vi.useRealTimers();
    }
    await t.settle();
    expect(line(t.row('local'))).toBe('Already on this Mac');
  });

  it('a short context is a hint, not a block', async () => {
    const t = await setup({ local: { state: 'ready', added: true, lowContext: 32768 } });
    expect(line(t.row('local'))).toBe('Works, but Ollama’s context is set low');
    expect(t.row('local').querySelector('.hmx-set-open')).not.toBeNull();
    t.act('local')!.click();
    await t.settle();
    expect(text(t.row('local'))).toContain('In the Ollama app, open Settings and move Context length to 64k or more.');
    expect(t.act('local')!.textContent!.trim()).toBe('Hide');
  });
});
