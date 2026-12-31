import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { AgentDto, GroupDto, HmuxApi, WorkspaceDto } from '../api.service';
import { Toasts } from '../toasts.service';
import { WorkspaceStore } from '../workspace-store';
import { LinkAgentMenuComponent } from './link-agent-menu.component';

const at = (id: string, name: string, over: Partial<AgentDto> = {}): AgentDto => ({ id, name, status: 'idle', kind: 'acp', acpAgent: 'claude', ...over });
const split: GroupDto = { id: 'g', tree: { type: 'split', dir: 'row', ratio: 0.5, a: { type: 'leaf', agentId: 'c2' }, b: { type: 'leaf', agentId: 't1' } } };
const agents = (link?: AgentDto['link']): AgentDto[] => [
  at('c1', 'Write tests'), at('c2', 'Fix login'), at('s1', 'helper', { parentId: 'c1' }), at('r1', 'review', { reviewOf: 'c1' }), at('p1', 'plan', { planOf: 'T-3' }),
  at('t1', 'Sporerack', { kind: 'shell', link }), at('t2', 'zsh', { kind: 'shell' }), at('t3', 'claude in a shell', { kind: 'shell', claudeActive: true }), at('k1', 'Claude Code', { kind: 'claude' }),
  at('x1', 'Codex', { acpAgent: 'codex' }), at('x2', 'Grok', { acpAgent: 'grok' }), at('x3', 'Local', { acpAgent: 'local' }),
];
const linked = { agentId: 'c1', name: 'Write tests', guide: false, opened: false };

async function render(link?: AgentDto['link'], list = agents(link), fails = false) {
  const act = () => vi.fn(async () => { if (fails) throw new Error('no room'); });
  const api = { linkTerminal: act(), unlinkTerminal: act() };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const other: WorkspaceDto = { id: 'w2', name: 'other', path: '/y', agents: [at('x', 'Elsewhere')], groups: [] };
  TestBed.inject(WorkspaceStore).workspaces.set([other, { id: 'w1', name: 'w', path: '/x', agents: list, groups: [split] }]);
  const f = TestBed.createComponent(LinkAgentMenuComponent);
  document.body.appendChild(f.nativeElement);
  f.componentRef.setInput('agent', list.find((a) => a.id === 't1')!);
  const closed = vi.fn();
  f.componentInstance.closed.subscribe(closed);
  f.detectChanges();
  await f.whenStable();
  const el = f.nativeElement as HTMLElement;
  const rows = () => [...el.querySelectorAll<HTMLButtonElement>('[role=menuitem]')];
  const pick = async (name: string) => {
    rows().find((r) => r.textContent!.includes(name))!.click();
    await new Promise((r) => setTimeout(r));
  };
  return { el, api, closed, pick, names: () => rows().map((r) => r.textContent!.trim()) };
}

describe('LinkAgentMenuComponent', () => {
  afterEach(() => document.body.querySelectorAll('[ng-version]').forEach((e) => e.remove()));

  it('lists this workspace’s agents, the one in the same split first; no terminals, subagents, reviewers or planners, and only Claude, which has the tools', async () => {
    const t = await render();
    expect(t.names()).toEqual(['Fix loginin this split', 'Write tests', 'Claude Code']);
    expect(t.el.textContent).toContain("Everything shown in this terminal can be sent to the agent's model.");
    expect(t.el.querySelector('.hd')!.textContent).toBe('Link to agent');
  });

  it('links to the one picked, and closes', async () => {
    const t = await render();
    await t.pick('Write tests');
    expect(t.api.linkTerminal).toHaveBeenCalledWith('t1', 'c1');
    expect(t.closed).toHaveBeenCalledTimes(1);
  });

  it('linked: marks its agent and offers Unlink', async () => {
    const t = await render(linked);
    expect(t.el.querySelector('.hd')!.textContent).toBe('Linked to');
    expect(t.names()).toContain('Write tests✓');
    expect(t.names().at(-1)).toBe('Unlink');
    await t.pick('Unlink');
    expect(t.api.unlinkTerminal).toHaveBeenCalledWith('t1');
  });

  it('without an agent it says so', async () => {
    const t = await render(undefined, [at('t1', 'Sporerack', { kind: 'shell' })]);
    expect(t.names()).toEqual([]);
    expect(t.el.textContent).toContain('No agents in this workspace');
  });

  it('Esc closes it; a link that fails says why', async () => {
    const t = await render(undefined, undefined, true);
    t.el.querySelector('[role=menu]')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(t.closed).toHaveBeenCalledTimes(1);
    await t.pick('Fix login');
    expect(TestBed.inject(Toasts).notice()).toContain('no room');
  });
});
