import { TestBed } from '@angular/core/testing';
import { Component } from '@angular/core';
import { AgentDto, HmuxApi } from './api.service';
import { TranscriptBlocksComponent } from './transcript-blocks.component';
import { Item } from './transcript-view';

@Component({
  imports: [TranscriptBlocksComponent],
  template: `<hmx-transcript-blocks [items]="items" [agents]="agents" />`,
})
class Host {
  items: Item[] = [];
  agents: AgentDto[] = [{ id: 'a7', name: 'Codex', status: 'running', kind: 'acp', acpAgent: 'codex' }];
}

function setup(items: Item[]) {
  const openUrl = vi.fn(async () => {});
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { openUrl } }] });
  const f = TestBed.createComponent(Host);
  f.componentInstance.items = items;
  f.detectChanges();
  return { f, openUrl, el: f.nativeElement as HTMLElement };
}

describe('TranscriptBlocksComponent markdown', () => {
  it("renders Claude's text as markdown", () => {
    const { el } = setup([{ type: 'text', text: '1. **Check.** Ask `the API`.\n\n## Doing this' }]);
    const block = el.querySelector('.text-block')!;
    expect(block.querySelector('strong')!.textContent).toBe('Check.');
    expect(block.querySelector('code')!.textContent).toBe('the API');
    expect(block.querySelector('h2')!.textContent).toBe('Doing this');
  });

  it('renders thinking as markdown too, but keeps the prompt as typed', () => {
    const { el } = setup([
      { type: 'prompt', text: 'make it **bold**' },
      { type: 'thinking', text: 'plan: **first** step' },
    ]);
    expect(el.querySelector('.prompt-text')!.textContent).toBe('make it **bold**');
    expect(el.querySelector('.thinking-text strong')!.textContent).toBe('first');
  });

  it('opens a web link in the browser instead of navigating the app', () => {
    const { el, openUrl } = setup([{ type: 'text', text: 'See [docs](https://tauri.app).' }]);
    const a = el.querySelector<HTMLAnchorElement>('.text-block a')!;
    const ev = new MouseEvent('click', { bubbles: true, cancelable: true });
    a.dispatchEvent(ev);
    expect(ev.defaultPrevented).toBe(true);
    expect(openUrl).toHaveBeenCalledWith('https://tauri.app');
  });
});

describe('TranscriptBlocksComponent messages between agents', () => {
  const line = (over: object): Item => ({ type: 'agent', how: 'from', who: 'Codex', name: 'Codex', text: 'It is **safe**.', ...over }) as Item;
  const words = (el: Element) => el.textContent!.replace(/\s+/g, ' ').trim();

  it('are one quiet line with the icon and name, and no status dot', () => {
    const { el } = setup([line({ how: 'to', who: 'a7' }), line({}), line({ how: 'failed' }), line({ who: 'Gone', name: 'Gone' })]);
    const lines = [...el.querySelectorAll('.agent-line')];
    expect(lines.map(words)).toEqual(['Messaged Codex', 'Message from Codex', 'Codex did not finish', 'Message from Gone']);
    expect(lines.map((l) => !!l.querySelector('.ic-codex'))).toEqual([true, true, true, false]);
    expect(el.querySelector('.dot')).toBeNull();
    expect(el.textContent).not.toContain('safe');
  });

  it('open on a click and close again', () => {
    const { el, f } = setup([line({})]);
    const b = el.querySelector<HTMLButtonElement>('.agent-line')!;
    b.click();
    f.detectChanges();
    expect(b.getAttribute('aria-expanded')).toBe('true');
    expect(el.querySelector('.agent-text strong')!.textContent).toBe('safe');
    b.click();
    f.detectChanges();
    expect(el.querySelector('.agent-text')).toBeNull();
  });

  it('open while find is on them', () => {
    const { el, f } = setup([line({}), { type: 'text', text: 'other' }]);
    const c = f.debugElement.children[0].componentInstance as TranscriptBlocksComponent;
    c.find('safe');
    f.detectChanges();
    expect(c.findState()).toEqual({ index: 0, total: 1 });
    expect(el.querySelector('.agent-text')).not.toBeNull();
    c.findClear();
    f.detectChanges();
    expect(el.querySelector('.agent-text')).not.toBeNull();
  });
});
