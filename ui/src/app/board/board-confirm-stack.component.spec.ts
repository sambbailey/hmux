import { Component, signal } from '@angular/core';
import { ComponentFixture, TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { BoardConfirmDto, BoardConfirmsEvent, HmuxApi } from '../api.service';
import { BoardConfirmStackComponent } from './board-confirm-stack.component';

const c = (id: number, agentId = 't1', ticketId = id): BoardConfirmDto => ({
  id, agentId, workspaceId: 'w1', ticketId, ticketTitle: `Ticket ${ticketId}`, action: 'delete', expiresMs: 0,
});

@Component({
  imports: [BoardConfirmStackComponent],
  template: `<div style="position: relative"><hmx-board-confirm-stack [agentId]="id()" /></div>`,
})
class Host {
  id = signal('t1');
}

async function flush(f: ComponentFixture<unknown>): Promise<void> {
  for (let i = 0; i < 3; i++) {
    await Promise.resolve();
    f.detectChanges();
  }
}

function setup(over: Partial<Record<'boardConfirms' | 'boardConfirmRespond', ReturnType<typeof vi.fn>>> = {}) {
  let onConfirms: (e: BoardConfirmsEvent) => void = () => {};
  const api = {
    boardConfirms: vi.fn().mockResolvedValue([] as BoardConfirmDto[]),
    onBoardConfirms: vi.fn((cb: (e: BoardConfirmsEvent) => void) => ((onConfirms = cb), Promise.resolve(() => {}))),
    boardConfirmRespond: vi.fn().mockResolvedValue(undefined),
    ...over,
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const f = TestBed.createComponent(Host);
  f.detectChanges();
  const el = f.nativeElement as HTMLElement;
  const cards = () => Array.from(el.querySelectorAll('hmx-board-confirm-card'));
  const btn = (card: Element, label: string) => Array.from(card.querySelectorAll('button')).find((b) => b.textContent!.trim() === label)!;
  return { f, el, api, cards, btn, push: (confirms: BoardConfirmDto[]) => onConfirms({ confirms }) };
}

describe('BoardConfirmStackComponent (terminal tabs)', () => {
  it('renders_nothing_until_this_tab_has_a_confirm', async () => {
    const t = setup();
    await flush(t.f);
    expect(t.el.querySelector('.stack')).toBeNull();
    t.push([c(1, 'other')]);
    await flush(t.f);
    expect(t.el.querySelector('.stack')).toBeNull();
  });

  it('shows_this_tabs_confirms_oldest_first', async () => {
    const t = setup();
    await flush(t.f);
    t.push([c(9), c(3), c(5, 'other')]);
    await flush(t.f);
    expect(t.cards().length).toBe(2);
    expect(t.cards()[0].textContent).toContain('Claude wants to delete T-3');
    expect(t.cards()[1].textContent).toContain('T-9');
  });

  it('shows_confirms_already_pending_when_the_tab_opens', async () => {
    const t = setup({ boardConfirms: vi.fn().mockResolvedValue([c(2)]) });
    await flush(t.f);
    expect(t.cards().length).toBe(1);
  });

  it('allow_and_deny_answer_the_backend', async () => {
    const t = setup();
    await flush(t.f);
    t.push([c(7), c(8)]);
    await flush(t.f);
    t.btn(t.cards()[0], 'Allow').click();
    t.btn(t.cards()[1], 'Deny').click();
    expect(t.api.boardConfirmRespond).toHaveBeenCalledWith(7, true);
    expect(t.api.boardConfirmRespond).toHaveBeenCalledWith(8, false);
    t.push([]);
    await flush(t.f);
    expect(t.cards().length).toBe(0);
  });

  it('a_failed_answer_shows_inline_and_keeps_the_card', async () => {
    const t = setup({ boardConfirmRespond: vi.fn().mockRejectedValue('That request is no longer open.') });
    await flush(t.f);
    t.push([c(7)]);
    await flush(t.f);
    t.btn(t.cards()[0], 'Allow').click();
    await flush(t.f);
    expect(t.cards()[0].querySelector('[role=alert]')!.textContent).toContain('That request is no longer open.');
  });
});
