import { TestBed } from '@angular/core/testing';
import { Component } from '@angular/core';
import { HmuxApi } from './api.service';
import { TranscriptBlocksComponent } from './transcript-blocks.component';
import { Item } from './transcript-view';

@Component({
  imports: [TranscriptBlocksComponent],
  template: `<hmx-transcript-blocks [items]="items" />`,
})
class Host {
  items: Item[] = [];
}

function setup(items: Item[]) {
  const openUrl = vi.fn(async () => {});
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { openUrl } }] });
  const f = TestBed.createComponent(Host);
  f.componentInstance.items = items;
  f.detectChanges();
  return { f, openUrl, el: f.nativeElement as HTMLElement };
}

describe('TranscriptBlocksComponent notes', () => {
  it('renders a note as a muted line, not as a prompt', () => {
    const { el } = setup([{ type: 'note', text: '[The user told subagent "tests": skip it]' }]);
    expect(el.querySelector('.note-line')!.textContent).toContain('told subagent "tests"');
    expect(el.querySelector('.prompt')).toBeNull();
  });
});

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
