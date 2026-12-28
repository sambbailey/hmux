import { signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { AboutYouService } from './about-you.service';
import { RuleSuggestionDto } from './api.service';
import { RuleSuggestionsComponent } from './rule-suggestions.component';

async function setup(n: number, fail?: (id: number) => string | null) {
  const rules = signal<RuleSuggestionDto[]>(Array.from({ length: n }, (_, i) => ({ id: i + 1, agentId: 'a1', text: `Rule ${i + 1}` })));
  const answer = vi.fn(async (id: number, _everywhere: boolean, _text: string) => {
    const why = fail?.(id);
    if (why) throw why;
    rules.update((all) => all.filter((r) => r.id !== id));
  });
  TestBed.configureTestingModule({ providers: [{ provide: AboutYouService, useValue: { forAgent: () => rules, answer } }] });
  const f = TestBed.createComponent(RuleSuggestionsComponent);
  f.componentRef.setInput('agentId', 'a1');
  document.body.appendChild(f.nativeElement);
  const el = f.nativeElement as HTMLElement;
  const settle = async () => {
    for (let i = 0; i < 4; i++) {
      f.detectChanges();
      await f.whenStable();
    }
  };
  await settle();
  const btn = (label: string) => Array.from(el.querySelectorAll('button')).find((b) => b.textContent!.trim() === label)!;
  const click = async (label: string) => (btn(label).click(), await settle());
  const boxes = () => Array.from(el.querySelectorAll<HTMLInputElement>('input[type=checkbox]'));
  const field = () => el.querySelector<HTMLInputElement>('.edit')!;
  const key = async (k: string) => {
    const e = new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true });
    const outer = vi.fn();
    document.body.addEventListener('keydown', outer, { once: true });
    field().dispatchEvent(e);
    document.body.removeEventListener('keydown', outer);
    await settle();
    return outer;
  };
  return { rules, answer, el, settle, btn, click, boxes, field, key };
}

describe('RuleSuggestionsComponent', () => {
  it('shows_nothing_without_suggestions', async () => {
    expect((await setup(0)).el.textContent!.trim()).toBe('');
  });

  it('rests_as_one_line_and_review_opens_a_ticked_list', async () => {
    const t = await setup(10);
    expect(t.el.textContent).toContain('10 suggested rules');
    expect(t.boxes().length).toBe(0);
    expect(t.el.contains(document.activeElement)).toBe(false);
    await t.click('Review');
    expect(t.boxes().length).toBe(10);
    expect(t.boxes().every((b) => b.checked)).toBe(true);
    await t.click('Hide');
    expect(t.boxes().length).toBe(0);
    expect(t.answer).not.toHaveBeenCalled();
  });

  it('uses_ticked_rules_then_turns_down_the_rest', async () => {
    const t = await setup(3);
    await t.click('Review');
    t.boxes()[0].click();
    await t.settle();
    await t.click('Use 2 rules');
    expect(t.answer.mock.calls).toEqual([[2, true, 'Rule 2'], [3, true, 'Rule 3'], [1, false, 'Rule 1']]);
    expect(t.el.textContent!.trim()).toBe('');
  });

  it('dismiss_turns_them_all_down', async () => {
    const t = await setup(2);
    await t.click('Dismiss');
    expect(t.answer.mock.calls.map((c) => c[1])).toEqual([false, false]);
  });

  it('nothing_ticked_disables_use', async () => {
    const t = await setup(1);
    await t.click('Review');
    t.boxes()[0].click();
    await t.settle();
    expect(t.btn('Use rule').disabled).toBe(true);
  });

  it('an_edited_rule_is_used_as_edited', async () => {
    const t = await setup(1);
    await t.click('Review');
    await t.click('Rule 1');
    expect(document.activeElement).toBe(t.field());
    t.field().value = 'Better rule';
    await t.key('Enter');
    await t.click('Use rule');
    expect(t.answer).toHaveBeenCalledWith(1, true, 'Better rule');
  });

  it('escape_and_blank_text_keep_the_rule_and_escape_goes_no_further', async () => {
    const t = await setup(1);
    await t.click('Review');
    await t.click('Rule 1');
    t.field().value = 'nonsense';
    expect(await t.key('Escape')).not.toHaveBeenCalled();
    expect(t.btn('Rule 1')).toBeTruthy();
    await t.click('Rule 1');
    t.field().value = '  ';
    await t.key('Enter');
    expect(t.btn('Rule 1')).toBeTruthy();
  });

  it('a_failure_keeps_the_unanswered_rules_and_says_why', async () => {
    const t = await setup(3, (id) => (id === 2 ? 'You have 30 rules. Remove one in Settings first.' : null));
    await t.click('Review');
    t.boxes()[2].click();
    await t.settle();
    await t.click('Use 2 rules');
    expect(t.rules().map((r) => r.id)).toEqual([2, 3]);
    expect(t.el.querySelector('[role=alert]')!.textContent).toContain('You have 30 rules.');
    expect(t.boxes().map((b) => b.checked)).toEqual([true, false]);
    expect(t.btn('Use 1 rule').disabled).toBe(false);
  });

  it('a_later_batch_starts_as_the_quiet_line', async () => {
    const t = await setup(1);
    await t.click('Review');
    await t.click('Use rule');
    t.rules.set([{ id: 9, agentId: 'a1', text: 'Later' }]);
    await t.settle();
    expect(t.btn('Review')).toBeTruthy();
  });
});
