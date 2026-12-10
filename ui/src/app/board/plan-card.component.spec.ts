import { Component, signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { TicketDto } from '../api.service';
import { PlanCardComponent } from './plan-card.component';

const ticket = (over: Partial<TicketDto> = {}): TicketDto =>
  ({ id: 1, title: 'T', design: 'D', plan: [], mockPath: null, ...over }) as unknown as TicketDto;

@Component({
  imports: [PlanCardComponent],
  template: `<hmx-plan-card [ticket]="t()" [subtasks]="[]" (openMock)="opened = opened + 1" />`,
})
class Host {
  t = signal<TicketDto>(ticket());
  opened = 0;
}

const openButton = (el: HTMLElement) =>
  [...el.querySelectorAll('button')].find((b) => b.textContent?.trim() === 'Open mock');

describe('PlanCardComponent mock', () => {
  it('shows no Open mock button without a mock', () => {
    const f = TestBed.createComponent(Host);
    f.detectChanges();
    expect(openButton(f.nativeElement)).toBeUndefined();
  });

  it('emits openMock from the Open mock button', () => {
    const f = TestBed.createComponent(Host);
    f.componentInstance.t.set(ticket({ mockPath: '/m/T-1.html' }));
    f.detectChanges();
    openButton(f.nativeElement)!.click();
    expect(f.componentInstance.opened).toBe(1);
  });
});
