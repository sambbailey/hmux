import { TestBed } from '@angular/core/testing';
import { Component } from '@angular/core';
import { HmuxApi, TeamTaskDto } from './api.service';
import { TeamTasksComponent } from './team-tasks.component';

@Component({ imports: [TeamTasksComponent], template: `<hmx-team-tasks agentId="a1" />` })
class Host {}

function setup(tasks: TeamTaskDto[]) {
  let onSubs: (e: { agentId: string }) => void = () => {};
  const api = {
    acpTeamTasks: vi.fn().mockResolvedValue(tasks),
    onAcpSubagents: vi.fn((cb: (e: { agentId: string }) => void) => ((onSubs = cb), Promise.resolve(() => {}))),
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const f = TestBed.createComponent(Host);
  return { f, api, el: f.nativeElement as HTMLElement, push: (id: string) => onSubs({ agentId: id }) };
}
async function flush(f: { detectChanges(): void; whenStable(): Promise<unknown> }) {
  for (let i = 0; i < 5; i++) {
    await Promise.resolve();
    f.detectChanges();
    await f.whenStable();
  }
}
const task = (id: number, over: Partial<TeamTaskDto> = {}): TeamTaskDto => ({ id, title: `t${id}`, detail: null, status: 'open', owner: null, note: null, ...over });

describe('TeamTasksComponent', () => {
  it('renders a row per task: #id title — status (owner)', async () => {
    const { f, el, api } = setup([task(1, { status: 'claimed', owner: 'tests' }), task(2, { status: 'done', owner: 'docs' }), task(3)]);
    await flush(f);
    expect(api.acpTeamTasks).toHaveBeenCalledWith('a1');
    const rows = Array.from(el.querySelectorAll('li')).map((r) => r.textContent!.replace(/\s+/g, ' ').trim());
    expect(rows).toEqual(['#1 t1 — claimed (tests)', '#2 t2 — done (docs)', '#3 t3 — open']);
  });

  it('shows the empty state', async () => {
    const { f, el } = setup([]);
    await flush(f);
    expect(el.textContent).toContain('No team tasks yet.');
    expect(el.querySelector('li')).toBeNull();
  });

  it('refetches on an acp-subagents event for its agent only', async () => {
    const { f, api, push } = setup([]);
    await flush(f);
    push('other');
    await flush(f);
    expect(api.acpTeamTasks).toHaveBeenCalledTimes(1);
    push('a1');
    await flush(f);
    expect(api.acpTeamTasks).toHaveBeenCalledTimes(2);
  });
});
