import { Component } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { TicketBarComponent } from './ticket-bar.component';

@Component({
  imports: [TicketBarComponent],
  template: `<hmx-ticket-bar [label]="'T-90'" [title]="title" [state]="'Done'" [dot]="'done'" (closed)="closed = closed + 1"><button class="act">Reset</button></hmx-ticket-bar>`,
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
});
