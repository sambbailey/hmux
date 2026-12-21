import { Component } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { TicketBarComponent } from './ticket-bar.component';

@Component({
  imports: [TicketBarComponent],
  template: `<hmx-ticket-bar [label]="'T-90'" [title]="title" [state]="'Done'" [dot]="'done'" [naming]="naming" [editable]="editable" (closed)="closed = closed + 1" (rename)="renamed = $event"><button class="act">Reset</button></hmx-ticket-bar>`,
})
class Host {
  title = 'Zero-intervention tickets';
  naming = false;
  editable = false;
  closed = 0;
  renamed = '';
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

  it('naming shows Naming… in the muted style', () => {
    const { el } = render({ naming: true });
    expect(el.querySelector('.tt.ph')?.textContent?.trim()).toBe('Naming…');
  });

  it('an editable title renames on blur when changed', () => {
    const { f, el, h } = render({ editable: true });
    el.querySelector<HTMLElement>('.tt')!.click();
    f.detectChanges();
    const input = el.querySelector<HTMLInputElement>('input.tt')!;
    input.value = 'New name';
    input.dispatchEvent(new Event('input'));
    input.dispatchEvent(new Event('blur'));
    expect(h.renamed).toBe('New name');
  });

  it('a read-only title does not edit on click', () => {
    const { f, el } = render();
    el.querySelector<HTMLElement>('.tt')!.click();
    f.detectChanges();
    expect(el.querySelector('input')).toBeNull();
  });
});
