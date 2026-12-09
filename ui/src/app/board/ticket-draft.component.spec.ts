import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi } from '../api.service';
import { TicketDraftComponent } from './ticket-draft.component';

async function setup(title = '', description = '') {
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { imagePreview: vi.fn(async () => '') } }] });
  const f = TestBed.createComponent(TicketDraftComponent);
  f.componentRef.setInput('expanded', true);
  f.componentRef.setInput('collapsible', false);
  f.componentRef.setInput('title', title);
  f.componentRef.setInput('description', description);
  document.body.appendChild(f.nativeElement);
  f.detectChanges();
  await f.whenStable();
  const out = { plan: 0, create: 0, save: 0, cancel: 0, dismiss: 0 };
  f.componentInstance.planWithAi.subscribe(() => out.plan++);
  f.componentInstance.create.subscribe(() => out.create++);
  f.componentInstance.saveDraft.subscribe(() => out.save++);
  f.componentInstance.cancel.subscribe(() => out.cancel++);
  f.componentInstance.dismiss.subscribe(() => out.dismiss++);
  const el = f.nativeElement as HTMLElement;
  const key = (target: Element, k: string, init: KeyboardEventInit = {}) => {
    const e = new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true, ...init });
    target.dispatchEvent(e);
    f.detectChanges();
    return e;
  };
  return { f, el, out, key, title: () => el.querySelector('.d-title') as HTMLInputElement };
}

const rows = (el: HTMLElement) => [...el.querySelectorAll<HTMLElement>('.qc-action')];
const rowText = (r: HTMLElement) => r.querySelector('.qc-label')?.textContent?.trim();

describe('TicketDraftComponent (quick capture)', () => {
  it('starts with just the title and a short list of what to do next', async () => {
    const { el, title } = await setup();
    expect(el.querySelector('.qc')).toBeTruthy();
    expect(document.activeElement).toBe(title());
    expect(el.querySelector('.d-desc')).toBeNull();
    expect(rows(el).map(rowText)).toEqual([
      'Create in Backlog',
      'Plan with AI first',
      'Add description and done when',
      'Make it an epic',
      'Save as draft',
      'Discard',
    ]);
    expect(rows(el)[0].getAttribute('aria-selected')).toBe('true');
  });

  it('arrow keys move the choice and Enter does it; nothing happens without a title', async () => {
    const { f, el, out, key, title } = await setup();
    key(title(), 'Enter');
    expect(out.create).toBe(0);
    f.componentRef.setInput('title', 'Contact form');
    f.detectChanges();
    key(title(), 'ArrowDown');
    expect(rows(el)[1].getAttribute('aria-selected')).toBe('true');
    key(title(), 'ArrowUp');
    key(title(), 'ArrowUp');
    expect(rows(el)[0].getAttribute('aria-selected')).toBe('true');
    key(title(), 'ArrowDown');
    key(title(), 'Enter');
    expect(out.plan).toBe(1);
    expect(out.create).toBe(0);
  });

  it('Enter on the first choice creates', async () => {
    const { out, key, title } = await setup('Contact form');
    key(title(), 'Enter');
    expect(out.create).toBe(1);
  });

  it('Tab from the title opens description and done when, in the same bar', async () => {
    const { f, el, key, title } = await setup('Contact form');
    const e = key(title(), 'Tab');
    await f.whenStable();
    f.detectChanges();
    expect(e.defaultPrevented).toBe(true);
    expect(el.querySelector('.qc-actions')).toBeNull();
    expect(el.querySelector('.d-desc')).toBeTruthy();
    expect(el.querySelector('.d-acc')?.getAttribute('placeholder')).toBe('- One line per thing that must be true');
    expect(document.activeElement).toBe(el.querySelector('.d-desc'));
  });

  it('opens straight into the details when there already is a description', async () => {
    const { el } = await setup('Contact form', 'Send messages');
    expect(el.querySelector('.d-desc')).toBeTruthy();
    expect(el.querySelector('.qc-actions')).toBeNull();
  });

  it('the details footer holds Task / Epic, a screenshot button, Plan with AI and Create', async () => {
    const { f, el, out } = await setup('Contact form', 'Send messages');
    const types = [...el.querySelectorAll<HTMLButtonElement>('.d-type button')];
    expect(types.map((b) => b.textContent?.trim())).toEqual(['Task', 'Epic']);
    types[1].click();
    f.detectChanges();
    expect(f.componentInstance.epic()).toBe(true);
    expect(el.querySelector('.qc-foot button[aria-label="Add screenshots"]')).toBeTruthy();
    (el.querySelector('.qc-foot .hmx-plan-btn') as HTMLButtonElement).click();
    expect(out.plan).toBe(1);
    (el.querySelector('.qc-foot .d-create') as HTMLButtonElement).click();
    expect(out.create).toBe(1);
  });

  it('cmd-J plans and cmd-E toggles epic from anywhere in the bar', async () => {
    const { f, el, out, key, title } = await setup('Contact form');
    key(title(), 'j', { code: 'KeyJ', metaKey: true });
    expect(out.plan).toBe(1);
    key(title(), 'e', { code: 'KeyE', metaKey: true });
    expect(f.componentInstance.epic()).toBe(true);
    expect(rowText(rows(el)[3])).toBe('Make it a task');
  });

  it('Esc closes and keeps the text; Discard throws it away', async () => {
    const { el, out, key, title } = await setup('Contact form');
    key(title(), 'Escape');
    expect(out.dismiss).toBe(1);
    expect(out.cancel).toBe(0);
    rows(el)[5].click();
    expect(out.cancel).toBe(1);
  });

  it('names the keys under the bar', async () => {
    const { el } = await setup('x');
    expect(el.querySelector('.qc-hints')?.textContent?.replace(/\s+/g, ' ').trim()).toBe('↑↓ choose · ↵ do it · ⇥ details · Esc close, keeps the text');
  });
});
