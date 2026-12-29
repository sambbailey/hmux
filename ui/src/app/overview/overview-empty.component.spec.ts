import { TestBed } from '@angular/core/testing';
import { WorkspaceDto } from '../api.service';
import { OverviewEmptyComponent } from './overview-empty.component';

const ws = (id: string, agents = 0, connectionId?: string): WorkspaceDto => ({ id, name: id, path: `/${id}`, connectionId, groups: [], agents: Array.from({ length: agents }, (_, i) => ({ id: `${id}${i}`, name: 'x', status: 'idle', kind: 'acp' as const })) });

describe('OverviewEmptyComponent', () => {
  function render(list: WorkspaceDto[], inputs: Record<string, unknown> = {}) {
    const f = TestBed.createComponent(OverviewEmptyComponent);
    f.componentRef.setInput('workspaces', list);
    f.componentRef.setInput('agents', ['claude']);
    for (const [k, v] of Object.entries(inputs)) f.componentRef.setInput(k, v);
    f.detectChanges();
    const el = f.nativeElement as HTMLElement;
    const made: unknown[] = [];
    f.componentInstance.create.subscribe((x) => made.push(x));
    const chips = () => [...el.querySelectorAll<HTMLButtonElement>('.kinds button')];
    const click = (e: HTMLElement) => (e.click(), f.detectChanges());
    return { f, el, made, chips, click };
  }

  it('without any agent it offers the added kinds and a terminal, in the chosen workspace', () => {
    const { el, made, chips, click } = render([ws('hmux'), ws('blog')], { selected: 'hmux' });
    expect(el.querySelector('h2')!.textContent).toBe('No agents yet');
    const names = chips().map((c) => c.textContent!.trim());
    expect(names[0]).toBe('Claude');
    expect(names).toContain('Terminal');
    expect(names).not.toContain('Codex');
    click(chips()[0]);
    click(el.querySelector<HTMLElement>('hmx-select .trigger')!);
    click([...el.querySelectorAll<HTMLElement>('hmx-select [role=option]')].find((o) => o.textContent!.includes('blog'))!);
    click(chips().find((c) => c.textContent!.trim() === 'Terminal')!);
    expect(made).toEqual([{ workspaceId: 'hmux', kind: 'acp' }, { workspaceId: 'blog', kind: 'shell' }]);
  });

  it('a workspace on another machine offers every kind', () => {
    const { chips } = render([ws('far', 0, 'r1')]);
    expect(chips().map((c) => c.textContent!.trim())).toContain('Codex');
  });

  it('with only idle ones it says so', () => {
    expect(render([ws('hmux', 1)]).el.querySelector('h2')!.textContent).toBe('No agents running');
  });

  it('without a workspace there is nothing to pick', () => {
    const { el, chips } = render([]);
    expect(chips()).toEqual([]);
    expect(el.querySelector('hmx-select')).toBeNull();
  });
});
