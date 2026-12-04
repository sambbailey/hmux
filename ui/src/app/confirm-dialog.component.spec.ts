import { Component } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { ConfirmDialogComponent } from './confirm-dialog.component';

@Component({
  imports: [ConfirmDialogComponent],
  template: `<hmx-confirm-dialog title="Delete?" body="Sure." [items]="[{ label: 'a', note: '2 commits' }]" confirmLabel="Delete" [danger]="true" (confirmed)="log.push('ok')" (cancelled)="log.push('no')" />`,
})
class Host {
  log: string[] = [];
}

describe('ConfirmDialogComponent', () => {
  async function mount() {
    const f = TestBed.createComponent(Host);
    f.detectChanges();
    await f.whenStable();
    return { f, el: f.nativeElement as HTMLElement };
  }

  it('renders chrome, items, and focuses Cancel', async () => {
    const { el } = await mount();
    expect(el.querySelector('hmx-confirm-dialog')!.classList).toContain('hmx-modal-backdrop');
    expect(el.textContent).toContain('2 commits');
    expect(document.activeElement?.textContent).toBe('Cancel');
  });

  it('Esc and backdrop cancel; Delete confirms', async () => {
    const { f, el } = await mount();
    const host = el.querySelector('hmx-confirm-dialog') as HTMLElement;
    host.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    host.click();
    (el.querySelector('.hmx-modal') as HTMLElement).click();
    ([...el.querySelectorAll('button')].find((b) => b.textContent === 'Delete') as HTMLButtonElement).click();
    expect(f.componentInstance.log).toEqual(['no', 'no', 'ok']);
  });

  it('Tab wraps within the dialog', async () => {
    const { el } = await mount();
    const host = el.querySelector('hmx-confirm-dialog') as HTMLElement;
    const btns = [...el.querySelectorAll('button')];
    btns[1].focus();
    host.dispatchEvent(new KeyboardEvent('keydown', { key: 'Tab', bubbles: true, cancelable: true }));
    expect(document.activeElement).toBe(btns[0]);
  });
});
