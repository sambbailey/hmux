import { TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { HmuxApi } from './api.service';
import { AddCommandComponent } from './add-command.component';

function setup(addCommand = vi.fn(async () => {})) {
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: { addCommand } }] });
  const f = TestBed.createComponent(AddCommandComponent);
  f.componentRef.setInput('workspaceId', 'w1');
  f.componentRef.setInput('projectName', 'Scran');
  const closed = vi.fn();
  f.componentInstance.close.subscribe(closed);
  f.detectChanges();
  const el = f.nativeElement as HTMLElement;
  const type = (sel: string, v: string) => {
    const i = el.querySelector(sel) as HTMLInputElement | HTMLTextAreaElement;
    i.value = v;
    i.dispatchEvent(new Event('input'));
  };
  const submit = async () => {
    (el.querySelector('button[type=submit]') as HTMLButtonElement).click();
    await f.whenStable();
    f.detectChanges();
  };
  return { f, el, type, submit, closed, addCommand };
}

describe('AddCommandComponent', () => {
  it('adds_with_env_and_closes', async () => {
    const t = setup();
    expect(t.el.textContent).toContain('Add command');
    expect(t.el.textContent).toContain('Scran');
    t.type('[name=name]', 'api');
    t.type('[name=command]', 'cargo run');
    t.type('[name=folder]', ' server ');
    t.type('[name=env]', 'PORT=8080\n\nURL=a=b\n');
    await t.submit();
    expect(t.addCommand).toHaveBeenCalledWith('w1', 'api', 'cargo run', 'server', [['PORT', '8080'], ['URL', 'a=b']]);
    expect(t.closed).toHaveBeenCalled();
  });

  it('env_line_without_equals_is_an_error', async () => {
    const t = setup();
    t.type('[name=name]', 'api');
    t.type('[name=command]', 'x');
    t.type('[name=env]', 'PORT');
    await t.submit();
    expect(t.addCommand).not.toHaveBeenCalled();
    expect(t.closed).not.toHaveBeenCalled();
    const env = t.el.querySelector('[name=env]')!;
    expect(env.classList).toContain('bad');
    expect(env.parentElement!.querySelector('.hmx-addcmd-err')!.textContent).toContain('PORT');
  });

  it('duplicate_name_error_shows_under_name', async () => {
    const t = setup(vi.fn(async () => Promise.reject('a command named api already exists')));
    t.type('[name=name]', 'api');
    t.type('[name=command]', 'x');
    await t.submit();
    expect(t.closed).not.toHaveBeenCalled();
    const name = t.el.querySelector('[name=name]')!;
    expect(name.classList).toContain('bad');
    expect(name.parentElement!.querySelector('.hmx-addcmd-err')!.textContent).toBe('A command named api already exists.');
    expect(t.el.querySelectorAll('.hmx-addcmd-err').length).toBe(1);
  });
});
