import { Component } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { TicketBarComponent } from './ticket-bar.component';

@Component({
  imports: [TicketBarComponent],
  template: `<hmx-ticket-bar [label]="'T-90'" [title]="title" [state]="'Done'" [dot]="'done'" (closed)="closed = closed + 1"><button class="act primary">Start</button><button barMore>Reset</button><button barMore>Delete</button><span class="keep" barMore data-keep-open><button>Copy</button></span></hmx-ticket-bar>`,
})
class Host {
  title = 'Zero-intervention tickets';
  closed = 0;
}

function render(over: Partial<Host> = {}) {
  const f = TestBed.createComponent(Host);
  Object.assign(f.componentInstance, over);
  f.detectChanges();
  return { f, el: f.nativeElement as HTMLElement, h: f.componentInstance };
}

describe('TicketBarComponent', () => {
  it('shows dot, id, title, state, projected actions and close', () => {
    const { el, h } = render();
    expect(el.querySelector('.dot')?.getAttribute('data-status')).toBe('done');
    expect(el.querySelector('.tid')?.textContent).toBe('T-90');
    expect(el.querySelector('.tt')?.textContent?.trim()).toBe('Zero-intervention tickets');
    expect(el.querySelector('.st')?.textContent).toContain('Done');
    expect(el.querySelector('.acts .act')).not.toBeNull();
    el.querySelector<HTMLButtonElement>('button[aria-label="Close ticket"]')!.click();
    expect(h.closed).toBe(1);
  });

  it('with no title it shows only the number and the state', () => {
    const { el } = render({ title: '' });
    expect(el.querySelector('.tt')).toBeNull();
    expect(el.querySelector('.st')?.textContent?.trim()).toBe('Done');
  });

  const texts = (root: Element, sel: string) => [...root.querySelectorAll(sel)].map((b) => b.textContent!.trim());
  const dots = (el: HTMLElement) => el.querySelector<HTMLButtonElement>('button[aria-label="More actions"]')!;
  const named = (el: HTMLElement, text: string) => [...el.querySelectorAll('button')].find((b) => b.textContent?.trim() === text)!;
  const key = (target: Element, k: string) => target.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));

  /** Rendered in the document (focus needs it), with the ⋯ opened. */
  function opened() {
    const r = render();
    document.body.appendChild(r.el);
    // jsdom has no container queries: show the ⋯ as a narrow page does, or it can't take focus back.
    dots(r.el).style.display = 'grid';
    dots(r.el).click();
    r.f.detectChanges();
    return r;
  }

  afterEach(() => document.body.replaceChildren());

  it('puts barMore content in the more group and the rest after it', () => {
    const { el } = render();
    expect(texts(el, '.acts .more .items button')).toEqual(['Reset', 'Delete', 'Copy']);
    expect(named(el, 'Start').closest('.acts')).not.toBeNull();
    expect(named(el, 'Start').closest('.more')).toBeNull();
    expect(texts(el, '.acts button').at(-1)).toBe('Start');
  });

  it('opens and closes the more group', () => {
    const { el, f } = opened();
    const items = el.querySelector('.items')!;
    expect(dots(el).getAttribute('aria-expanded')).toBe('true');
    expect(items.classList).toContain('open');
    expect(items.classList).toContain('hmx-pop');
    expect(document.activeElement).toBe(named(el, 'Reset'));
    named(el, 'Reset').click();
    f.detectChanges();
    expect(dots(el).getAttribute('aria-expanded')).toBe('false');
    expect(items.classList).not.toContain('open');
  });

  it('stays open for data-keep-open content', () => {
    const { el, f } = opened();
    named(el, 'Copy').click();
    f.detectChanges();
    expect(dots(el).getAttribute('aria-expanded')).toBe('true');
  });

  it('Escape closes only the more group', () => {
    const { el, f } = opened();
    const seen: string[] = [];
    el.addEventListener('keydown', (e) => seen.push((e as KeyboardEvent).key));
    key(named(el, 'Reset'), 'Escape');
    f.detectChanges();
    expect(dots(el).getAttribute('aria-expanded')).toBe('false');
    expect(document.activeElement).toBe(dots(el));
    expect(seen).toEqual([]);
    key(dots(el), 'Escape');
    expect(seen).toEqual(['Escape']);
  });

  it('arrows move and a press outside closes', () => {
    const { el, f } = opened();
    key(named(el, 'Reset'), 'ArrowDown');
    expect(document.activeElement).toBe(named(el, 'Delete'));
    document.body.dispatchEvent(new Event('pointerdown', { bubbles: true }));
    f.detectChanges();
    expect(dots(el).getAttribute('aria-expanded')).toBe('false');
  });
});
