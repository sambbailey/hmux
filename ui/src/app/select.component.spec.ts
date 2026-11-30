import { TestBed } from '@angular/core/testing';
import { Component, signal } from '@angular/core';
import { SelectComponent, SelectOption } from './select.component';

const OPTS: SelectOption[] = [
  { value: '', label: 'Default (recommended)' },
  { value: 'a', label: 'Opus 5.5' },
  { value: 'b', label: 'Sonnet 5.5' },
];

@Component({
  imports: [SelectComponent],
  template: `<hmx-select ariaLabel="Model" [options]="opts" [value]="val()" (changed)="got.push($event)" />`,
})
class Host {
  opts = OPTS;
  val = signal('a');
  got: string[] = [];
}

async function setup() {
  const f = TestBed.createComponent(Host);
  f.detectChanges();
  await f.whenStable();
  const el: HTMLElement = f.nativeElement;
  const settle = async () => {
    f.detectChanges();
    await f.whenStable();
  };
  const trigger = () => el.querySelector<HTMLButtonElement>('button.trigger')!;
  const panel = () => el.querySelector<HTMLElement>('.panel');
  const rows = () => Array.from(el.querySelectorAll<HTMLElement>('.panel .row'));
  const open = async () => {
    trigger().click();
    await settle();
  };
  const key = async (k: string) => {
    panel()!.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
    await settle();
  };
  return { f, el, settle, trigger, panel, rows, open, key, host: f.componentInstance };
}

describe('SelectComponent', () => {
  it('shows the selected option label on a closed trigger', async () => {
    const { trigger, panel } = await setup();
    expect(trigger().textContent).toContain('Opus 5.5');
    expect(trigger().getAttribute('aria-label')).toBe('Model');
    expect(panel()).toBeNull();
  });

  it('opens a panel of every option with a check on the selected one', async () => {
    const { open, rows } = await setup();
    await open();
    expect(rows().map((r) => r.querySelector('.label')!.textContent)).toEqual(OPTS.map((o) => o.label));
    expect(rows().map((r) => !!r.querySelector('.check'))).toEqual([false, true, false]);
  });

  it('click emits the value and closes', async () => {
    const { open, rows, settle, host, panel } = await setup();
    await open();
    rows()[2].click();
    await settle();
    expect(host.got).toEqual(['b']);
    expect(panel()).toBeNull();
  });

  it('arrows start on the selected option; Enter picks; Escape closes without emitting', async () => {
    const { open, key, host, panel } = await setup();
    await open();
    await key('ArrowUp');
    await key('Enter');
    expect(host.got).toEqual(['']);
    await open();
    await key('Escape');
    expect(panel()).toBeNull();
    expect(host.got).toEqual(['']);
  });

  it('an unknown value shows the first option label', async () => {
    const { host, f, trigger } = await setup();
    host.val.set('zzz');
    f.detectChanges();
    expect(trigger().textContent).toContain('Default (recommended)');
  });
});
