import { TestBed } from '@angular/core/testing';
import { MergedSummaryComponent } from './merged-summary.component';
import type { OpenTicket } from './open-tickets.service';
import { openTicket } from './testing';

describe('MergedSummaryComponent', () => {
  function render(over: Partial<OpenTicket> = {}) {
    const f = TestBed.createComponent(MergedSummaryComponent);
    f.componentRef.setInput('ticket', { connection: 'local', t: openTicket({ id: 94, title: 'Log why it stopped', state: 'done', sinceMs: 0, activeMs: 72 * 60_000, ...over }) });
    f.componentRef.setInput('now', 31 * 60_000);
    f.detectChanges();
    return { f, el: f.nativeElement as HTMLElement };
  }

  it('says what was merged, when and how long it took', () => {
    const { f, el } = render();
    expect(el.querySelector('h2')!.textContent).toBe('Log why it stopped');
    expect(el.querySelector('.when')!.textContent!.trim()).toBe('Merged 31m ago · Took 1h 12m');
    let opened = 0;
    f.componentInstance.openTicket.subscribe(() => opened++);
    el.querySelector<HTMLElement>('button')!.click();
    expect(opened).toBe(1);
  });

  it('leaves out what it does not know', () => {
    expect(render({ activeMs: null }).el.querySelector('.when')!.textContent!.trim()).toBe('Merged 31m ago');
    expect(render({ activeMs: null, nothingToDo: true, sinceMs: 31 * 60_000 }).el.querySelector('.when')!.textContent!.trim()).toBe('Nothing to do, closed just now');
  });
});
