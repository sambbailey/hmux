import { Component, signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { RuleSuggestionDto } from './api.service';
import { RuleCardComponent } from './rule-card.component';

@Component({
  imports: [RuleCardComponent],
  template: `<hmx-rule-card [suggestion]="s()" [error]="err()" (decide)="got.push($event)" />`,
})
class Host {
  s = signal<RuleSuggestionDto>({ id: 1, agentId: 'a1', text: 'Be brief' });
  err = signal<string | null>(null);
  got: { everywhere: boolean; text: string }[] = [];
}

function setup() {
  const f = TestBed.createComponent(Host);
  f.detectChanges();
  const el = f.nativeElement as HTMLElement;
  const input = el.querySelector('input')!;
  const btn = (label: string) => Array.from(el.querySelectorAll('button')).find((b) => b.textContent!.trim() === label)!;
  const type = (text: string) => {
    input.value = text;
    input.dispatchEvent(new Event('input'));
    f.detectChanges();
  };
  const key = (k: string) => {
    input.dispatchEvent(new KeyboardEvent('keydown', { key: k, bubbles: true, cancelable: true }));
    f.detectChanges();
  };
  return { f, el, input, btn, type, key, got: f.componentInstance.got };
}

describe('RuleCardComponent', () => {
  it('shows_the_rule_in_an_input_without_taking_focus', () => {
    const t = setup();
    expect(t.el.textContent).toContain('Remember this about you?');
    expect(t.el.textContent).toContain('From this chat');
    expect(t.input.value).toBe('Be brief');
    expect(t.input.getAttribute('aria-label')).toBe('Rule');
    expect(t.input.maxLength).toBe(200);
    expect(document.activeElement).not.toBe(t.input);
  });

  it('edited_text_is_sent_with_use_everywhere', () => {
    const t = setup();
    t.type('Be very brief');
    t.btn('Use everywhere').click();
    t.key('Enter');
    const sent = { everywhere: true, text: 'Be very brief' };
    expect(t.got).toEqual([sent, sent]);
  });

  it('just_here_sends_everywhere_false', () => {
    const t = setup();
    t.btn('Just here').click();
    expect(t.got).toEqual([{ everywhere: false, text: 'Be brief' }]);
  });

  it('blank_text_disables_use_everywhere', () => {
    const t = setup();
    t.type('   ');
    expect(t.btn('Use everywhere').disabled).toBe(true);
    t.key('Enter');
    expect(t.got).toEqual([]);
  });

  it('escape_restores_the_text_without_deciding', () => {
    const t = setup();
    t.type('nonsense');
    t.key('Escape');
    expect(t.input.value).toBe('Be brief');
    expect(t.got).toEqual([]);
  });

  it('an_edit_survives_a_refreshed_suggestion', () => {
    const t = setup();
    t.type('Half typed');
    t.f.componentInstance.s.set({ id: 1, agentId: 'a1', text: 'Be brief' });
    t.f.detectChanges();
    expect(t.input.value).toBe('Half typed');
  });
});
