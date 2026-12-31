import { Component, signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { BoardConfirmDto } from '../api.service';
import { BoardConfirmCardComponent } from './board-confirm-card.component';

const confirm = (over: Partial<BoardConfirmDto> = {}): BoardConfirmDto => ({
  id: 7, agentId: 'a1', workspaceId: 'w1', ticketId: 4, ticketTitle: 'Fix login redirect', action: 'delete', expiresMs: 0, ...over,
});

@Component({
  imports: [BoardConfirmCardComponent],
  template: `<hmx-board-confirm-card [confirm]="c()" [error]="err()" (decide)="got.push($event)" />`,
})
class Host {
  c = signal(confirm());
  err = signal<string | null>(null);
  got: boolean[] = [];
}

function setup(c: BoardConfirmDto) {
  const f = TestBed.createComponent(Host);
  f.componentInstance.c.set(c);
  f.detectChanges();
  const el = f.nativeElement as HTMLElement;
  const btn = (label: string) => Array.from(el.querySelectorAll('button')).find((b) => b.textContent!.trim() === label)!;
  return { f, el, btn };
}

describe('BoardConfirmCardComponent', () => {
  it('delete_reads_claude_wants_to_delete_with_title', () => {
    const t = setup(confirm());
    expect(t.el.textContent).toContain('Claude wants to delete T-4');
    expect(t.el.textContent).toContain('Fix login redirect');
    expect(t.el.textContent).toContain('Waiting for you');
    expect(t.btn('Allow').classList).toContain('danger');
  });

  it('names a sub-task by the label the backend sends', () => {
    const t = setup(confirm({ ticketLabel: 'T-2.1' }));
    expect(t.el.querySelector('.q-head-title')!.textContent).toBe('Claude wants to delete T-2.1');
    expect(t.el.querySelector('.t-id')!.textContent).toBe('T-2.1');
  });

  it('names a schedule in the head and shows what changes', () => {
    const t = setup(confirm({ ticketId: 0, ticketLabel: 'the schedule “Daily review”', ticketTitle: '', action: 'update', notes: 'When: Weekdays at 07:00' }));
    expect(t.el.querySelector('.q-head-title')!.textContent).toBe('Claude wants to change the schedule “Daily review”');
    expect(t.el.querySelector('.q-msg')).toBeNull();
    expect(t.el.querySelector('blockquote')!.textContent).toBe('When: Weekdays at 07:00');
    expect(t.btn('Allow').classList).not.toContain('danger');
  });

  it('start_is_not_danger', () => {
    const t = setup(confirm({ action: 'start' }));
    expect(t.el.textContent).toContain('Claude wants to start T-4');
    expect(t.btn('Allow').classList).not.toContain('danger');
  });

  it('send_back_shows_notes_as_text_not_html', () => {
    const t = setup(confirm({ action: 'send_back', notes: '<b>x</b>' }));
    expect(t.el.textContent).toContain('Claude wants to send back T-4');
    expect(t.el.querySelector('blockquote')!.textContent).toBe('<b>x</b>');
    expect(t.el.querySelector('b')).toBeNull();
  });

  it('move_names_the_target_column', () => {
    const t = setup(confirm({ action: 'move', to: 'in_progress' }));
    expect(t.el.querySelector('.to')!.textContent).toBe('to In Progress');
  });

  it('buttons_emit_allow_and_deny', () => {
    const t = setup(confirm());
    t.btn('Allow').click();
    t.btn('Deny').click();
    expect(t.f.componentInstance.got).toEqual([true, false]);
  });

  it('enter_allows_escape_denies_when_focused', () => {
    const t = setup(confirm());
    const card = t.el.querySelector<HTMLElement>('.q')!;
    card.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    card.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(t.f.componentInstance.got).toEqual([true, false]);
  });

  it('shows_an_error', () => {
    const t = setup(confirm());
    t.f.componentInstance.err.set('That request is no longer open.');
    t.f.detectChanges();
    expect(t.el.querySelector('[role=alert]')!.textContent).toContain('no longer open');
  });
});
