import { TestBed } from '@angular/core/testing';
import { NeedsClaudeComponent } from './needs-claude.component';

describe('NeedsClaudeComponent', () => {
  it('says what needs Claude and offers to add it', () => {
    const f = TestBed.createComponent(NeedsClaudeComponent);
    f.componentRef.setInput('what', 'Tickets run on Claude.');
    let adds = 0;
    f.componentInstance.add.subscribe(() => adds++);
    f.detectChanges();
    const el: HTMLElement = f.nativeElement;
    expect(el.querySelector('span')!.textContent).toBe('Tickets run on Claude.');
    const b = el.querySelector<HTMLButtonElement>('button.hmx-gbtn')!;
    expect(b.textContent!.trim()).toBe('Add Claude');
    b.click();
    expect(adds).toBe(1);
  });
});
