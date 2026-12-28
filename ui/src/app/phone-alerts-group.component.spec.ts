import { TestBed } from '@angular/core/testing';
import { signal } from '@angular/core';
import { PhoneAlertsGroupComponent } from './phone-alerts-group.component';
import { PhoneAlertsService, PhoneRow } from './phone-alerts.service';

function setup(phones: PhoneRow[], on = true) {
  const svc = {
    on: signal(on),
    phones: signal(phones),
    setOn: vi.fn(async () => {}),
    remove: vi.fn(async () => {}),
    test: vi.fn(async () => {}),
  };
  TestBed.configureTestingModule({ providers: [{ provide: PhoneAlertsService, useValue: svc }] });
  const f = TestBed.createComponent(PhoneAlertsGroupComponent);
  f.detectChanges();
  const el: HTMLElement = f.nativeElement;
  const btn = (label: string) =>
    Array.from(el.querySelectorAll<HTMLButtonElement>('button')).find((b) => b.textContent!.trim() === label)!;
  return { f, el, svc, btn, sw: el.querySelector<HTMLButtonElement>('[role=switch]')! };
}

const at = new Date();
at.setHours(14, 20, 0, 0);
const row: PhoneRow = { id: 'p', name: 'iPhone', lastAlertMs: at.getTime(), error: null };

describe('PhoneAlertsGroupComponent', () => {
  it('says how to add a phone when there is none', () => {
    const { el, sw } = setup([]);
    expect(el.textContent).toContain('Alert my iPhone');
    expect(el.textContent).toContain('Open hmux on your iPhone and allow alerts.');
    expect(sw.disabled).toBe(true);
    expect(sw.getAttribute('aria-checked')).toBe('false');
  });

  it('shows the phone and its last alert', () => {
    const { el, sw } = setup([row]);
    expect(el.textContent).toContain("Only when you've been away from this Mac for 2 minutes.");
    expect(el.textContent).toContain('Last alert 14:20');
    expect(sw.getAttribute('aria-checked')).toBe('true');
  });

  it('shows why the last alert failed instead', () => {
    const { el } = setup([{ ...row, error: 'Apple refused the last alert: the push key was revoked or does not match.' }]);
    expect(el.querySelector('.err')!.textContent).toContain('the push key was revoked');
    expect(el.textContent).not.toContain('Last alert 14:20');
  });

  it('switches and sends a test', () => {
    const { svc, btn, sw } = setup([row]);
    sw.click();
    expect(svc.setOn).toHaveBeenCalledWith(false);
    btn('Send test').click();
    expect(svc.test).toHaveBeenCalledWith('p');
  });

  it('asks before it removes, and says how to add the phone again', async () => {
    const { f, el, svc, btn } = setup([row]);
    btn('Remove').click();
    f.detectChanges();
    expect(svc.remove).not.toHaveBeenCalled();
    const dialog = el.querySelector('hmx-confirm-dialog')!;
    expect(dialog.textContent).toContain(
      "It gets no more alerts. To add it again, turn hmux's notifications off in the iPhone's Settings, open hmux, then turn them on and open it again.",
    );
    Array.from(dialog.querySelectorAll<HTMLButtonElement>('button')).find((b) => b.textContent!.trim() === 'Remove')!.click();
    expect(svc.remove).toHaveBeenCalledWith('p');
  });

  it('says when a change did not work', async () => {
    const { f, el, svc, sw } = setup([row]);
    svc.setOn.mockRejectedValueOnce('disk full');
    sw.click();
    await f.whenStable();
    f.detectChanges();
    expect(el.querySelector('[role=alert]')!.textContent).toContain('disk full');
  });
});
