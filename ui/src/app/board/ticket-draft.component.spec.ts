import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi } from '../api.service';
import { TicketDraftComponent } from './ticket-draft.component';

async function setup(title = '') {
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { imagePreview: vi.fn(async () => '') } }] });
  const f = TestBed.createComponent(TicketDraftComponent);
  f.componentRef.setInput('expanded', true);
  f.componentRef.setInput('title', title);
  document.body.appendChild(f.nativeElement);
  f.detectChanges();
  await f.whenStable();
  const planned: number[] = [];
  f.componentInstance.planWithAi.subscribe(() => planned.push(1));
  return { f, el: f.nativeElement as HTMLElement, planned };
}

const planBtn = (el: HTMLElement) => el.querySelector('.hmx-plan-btn') as HTMLButtonElement;

describe('TicketDraftComponent (New ticket)', () => {
  it('Type is a Task / Epic choice in the rail', async () => {
    const { f, el } = await setup('x');
    const types = [...el.querySelectorAll<HTMLButtonElement>('.rail .d-type button')];
    expect(types.map((b) => b.textContent?.trim())).toEqual(['Task', 'Epic']);
    expect(types[0].getAttribute('aria-pressed')).toBe('true');
    types[1].click();
    f.detectChanges();
    expect(types[1].getAttribute('aria-pressed')).toBe('true');
    expect(f.componentInstance.epic()).toBe(true);
  });

  it('Plan with AI waits for a title, then asks the board to plan', async () => {
    const { f, el, planned } = await setup();
    expect(planBtn(el).disabled).toBe(true);
    f.componentRef.setInput('title', 'Multi-select');
    f.detectChanges();
    expect(planBtn(el).disabled).toBe(false);
    planBtn(el).click();
    expect(planned.length).toBe(1);
  });

  it('cmd-J plans from the title field', async () => {
    const { el, planned } = await setup('Multi-select');
    el.querySelector('.d-title')!.dispatchEvent(new KeyboardEvent('keydown', { key: 'j', code: 'KeyJ', metaKey: true, bubbles: true }));
    expect(planned.length).toBe(1);
  });

  it('the footer names the keys', async () => {
    const { el } = await setup('x');
    expect(el.querySelector('.hints')?.textContent?.replace(/\s+/g, ' ').trim()).toBe('⌘↵ create · ⌘J plan with AI · Esc back to the board');
  });
});
