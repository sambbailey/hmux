import { ComponentFixture, TestBed } from '@angular/core/testing';
import { vi } from 'vitest';
import { AboutYouDto, HmuxApi } from './api.service';
import { AboutYouSettingsComponent } from './about-you-settings.component';

const dto = (over: Partial<AboutYouDto> = {}): AboutYouDto => ({
  available: true, writable: true, enabled: true, max: 30, rules: ['Be brief', 'Test first'], suggestions: [], ...over,
});

async function flush(f: ComponentFixture<unknown>): Promise<void> {
  for (let i = 0; i < 3; i++) {
    await Promise.resolve();
    f.detectChanges();
  }
  await f.whenStable();
}

async function setup(state = dto(), over: Record<string, unknown> = {}) {
  const api = {
    aboutYou: vi.fn().mockResolvedValue(state),
    onAboutYouChanged: vi.fn(() => Promise.resolve(() => {})),
    aboutYouSetEnabled: vi.fn().mockResolvedValue(undefined),
    aboutYouUpdateRule: vi.fn().mockResolvedValue(undefined),
    ...over,
  };
  TestBed.configureTestingModule({ providers: [{ provide: HmuxApi, useValue: api }] });
  const f = TestBed.createComponent(AboutYouSettingsComponent);
  f.detectChanges();
  await flush(f);
  const el = f.nativeElement as HTMLElement;
  const q = <T extends Element>(s: string) => el.querySelector<T>(s)!;
  const btn = (label: string) =>
    Array.from(el.querySelectorAll('button')).find((b) => (b.getAttribute('aria-label') ?? b.textContent!.trim()) === label)!;
  const key = async (k: string) => {
    const e = new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true });
    q('input').dispatchEvent(e);
    await flush(f);
    return e;
  };
  const edit = async (text: string) => {
    btn('Edit').click();
    await flush(f);
    const input = q<HTMLInputElement>('input');
    input.value = text;
    input.dispatchEvent(new Event('input'));
    await flush(f);
  };
  return { f, el, q, btn, key, edit, api };
}

describe('AboutYouSettingsComponent', () => {
  it('lists_rules_with_the_count', async () => {
    const t = await setup();
    expect(t.q('h3').textContent).toContain('About you');
    expect(t.q('.count').textContent!.trim()).toBe('2 of 30');
    expect(Array.from(t.el.querySelectorAll('.rule .t')).map((r) => r.textContent!.trim())).toEqual(['Be brief', 'Test first']);
    expect(t.el.textContent).toContain('New Claude sessions load these');
  });

  it('says_when_there_are_no_rules', async () => {
    const t = await setup(dto({ rules: [] }));
    expect(t.el.textContent).toContain('No rules yet. Correct an agent and it can suggest one.');
  });

  it('edit_saves_old_and_new_text', async () => {
    const t = await setup();
    await t.edit('Be very brief');
    t.btn('Save').click();
    await flush(t.f);
    expect(t.api.aboutYouUpdateRule).toHaveBeenCalledWith('Be brief', 'Be very brief');
    expect(t.el.querySelector('input')).toBeNull();
    await t.edit('Be terse');
    await t.key('Enter');
    expect(t.api.aboutYouUpdateRule).toHaveBeenLastCalledWith('Be brief', 'Be terse');
  });

  it('a_failed_edit_shows_under_its_row', async () => {
    const t = await setup(dto(), { aboutYouUpdateRule: vi.fn().mockRejectedValue('You already have that rule.') });
    await t.edit('Test first');
    await t.key('Enter');
    expect(t.q('[role=alert]').textContent).toContain('You already have that rule.');
    expect(t.el.querySelector('input')).not.toBeNull();
  });

  it('escape_cancels_the_edit_and_keeps_settings_open', async () => {
    const t = await setup();
    await t.edit('nonsense');
    const above = vi.fn();
    document.addEventListener('keydown', above);
    const e = await t.key('Escape');
    document.removeEventListener('keydown', above);
    expect(e.defaultPrevented).toBe(true);
    expect(above).not.toHaveBeenCalled();
    expect(t.el.querySelector('input')).toBeNull();
    expect(t.api.aboutYouUpdateRule).not.toHaveBeenCalled();
  });

  it('remove_sends_null', async () => {
    const t = await setup();
    t.btn('Remove').click();
    expect(t.api.aboutYouUpdateRule).toHaveBeenCalledWith('Be brief', null);
  });

  it('the_switch_sets_enabled', async () => {
    const t = await setup();
    const sw = t.q<HTMLButtonElement>('[role=switch]');
    expect(sw.getAttribute('aria-checked')).toBe('true');
    sw.click();
    expect(t.api.aboutYouSetEnabled).toHaveBeenCalledWith(false);
  });

  it('find_rules_asks_the_app', async () => {
    const t = await setup();
    const asked = vi.fn();
    t.f.componentInstance.findRules.subscribe(asked);
    t.btn('Find rules').click();
    expect(asked).toHaveBeenCalled();
  });

  it('find_rules_is_disabled_when_learning_is_off', async () => {
    const t = await setup(dto({ enabled: false }));
    expect(t.btn('Find rules').disabled).toBe(true);
  });

  it('not_writable_hides_the_edit_controls', async () => {
    const t = await setup(dto({ writable: false }));
    expect(t.btn('Edit')).toBeUndefined();
    expect(t.btn('Remove')).toBeUndefined();
    expect(t.btn('Find rules').disabled).toBe(true);
    expect(t.el.textContent).toContain("This build of hmux never changes Claude Code's files.");
    expect(t.el.textContent).not.toContain('New Claude sessions load these');
  });

  it('unavailable_renders_nothing', async () => {
    const t = await setup(dto({ available: false }));
    expect(t.el.textContent!.trim()).toBe('');
  });
});
