import { TestBed } from '@angular/core/testing';
import { Component } from '@angular/core';
import { AgentIconComponent } from './agent-icon.component';
import { AgentDto, Heat } from './api.service';
import { TERMINAL_ICON } from './terminal-icon';

@Component({
  imports: [AgentIconComponent],
  template: `<hmx-agent-icon [agent]="agent" [connecting]="connecting" [heat]="heat ?? null" />`,
})
class Host {
  agent: AgentDto = { id: 'a1', name: 'agent 1', status: 'idle' };
  connecting = false;
  heat?: Heat | null = null;
}

describe('AgentIconComponent', () => {
  function dot(h: Host) {
    const f = TestBed.createComponent(Host);
    Object.assign(f.componentInstance, h);
    f.detectChanges();
    return (f.nativeElement as HTMLElement).querySelector('.dot');
  }

  it('a teammate wears its character in place of the Claude mark, with no dot when still', () => {
    const render = (over: Partial<AgentDto>, still = false) => {
      const f = TestBed.createComponent(AgentIconComponent);
      f.componentRef.setInput('agent', { id: 'a', name: 'ui', status: 'running', kind: 'acp', ...over });
      f.componentRef.setInput('still', still);
      f.detectChanges();
      return f.nativeElement as HTMLElement;
    };
    const mate = render({ teammate: true });
    expect(mate.querySelector('hmx-mate-icon')!.getAttribute('data-job')).toBe('frontend');
    expect(mate.querySelector('hmx-mate-icon .dot')!.getAttribute('data-dot')).toBe('running');
    expect(mate.querySelector('.ic-claude, .kind > .dot')).toBeNull();
    expect(render({ teammate: true }, true).querySelector('.dot')).toBeNull();
    expect(render({}).querySelector('.ic-claude')).toBeTruthy();
    expect(render({}).querySelector('hmx-mate-icon')).toBeNull();
  });

  it('an idle dot is still while nothing is connecting', () => {
    expect(dot({ agent: { id: 'a', name: 'n', status: 'idle' }, connecting: false })!.classList.contains('pulse')).toBe(false);
  });

  it('the dot flashes while the pane is connecting, whatever the status', () => {
    expect(dot({ agent: { id: 'a', name: 'n', status: 'idle' }, connecting: true })!.classList.contains('pulse')).toBe(true);
    expect(dot({ agent: { id: 'a', name: 'n', status: 'needs_you' }, connecting: true })!.classList.contains('pulse')).toBe(true);
  });

  it('a finished tab wears a still green done dot', () => {
    const d = dot({ agent: { id: 'a', name: 'n', status: 'done' }, connecting: false })!;
    expect(d.getAttribute('data-dot')).toBe('done');
    expect(d.classList.contains('pulse')).toBe(false);
  });

  it('only a command tab marks its running dot, which is drawn green', () => {
    const cmd = dot({ agent: { id: 'a', name: 'n', status: 'running', kind: 'shell', runName: 'dev' }, connecting: false })!;
    expect(cmd.getAttribute('data-dot')).toBe('running');
    expect(cmd.hasAttribute('data-cmd')).toBe(true);
    const agent = dot({ agent: { id: 'a', name: 'n', status: 'running' }, connecting: false })!;
    expect(agent.hasAttribute('data-cmd')).toBe(false);
  });

  it('a ticket at its checks: a still hollow dot waiting, a pulsing one running, never done or idle', () => {
    for (const status of ['idle', 'done', 'running']) {
      const at = (state: 'waiting' | 'running') => dot({ agent: { id: 'a', name: 'n', status, kind: 'acp', checks: { state, sinceMs: 0 } }, connecting: false })!;
      const waiting = at('waiting');
      expect([waiting.getAttribute('data-dot'), waiting.classList.contains('pulse'), waiting.classList.contains('throb')]).toEqual(['limited', false, false]);
      const running = at('running');
      expect([running.getAttribute('data-dot'), running.classList.contains('pulse'), running.classList.contains('throb')]).toEqual(['checks', true, false]);
    }
    const asks = dot({ agent: { id: 'a', name: 'n', status: 'needs_you', checks: { state: 'running', sinceMs: 0 } }, connecting: false })!;
    expect(asks.getAttribute('data-dot')).toBe('needs_you');
  });

  it('an agent waiting for the usage limit wears a still hollow dot', () => {
    const d = dot({ agent: { id: 'a', name: 'n', status: 'running', kind: 'acp', limitedUntil: 1_000 }, connecting: false })!;
    expect(d.getAttribute('data-dot')).toBe('limited');
    expect(d.classList.contains('pulse')).toBe(false);
  });

  it('a running agent throbs, and its dot carries its heat', () => {
    for (const heat of ['active', 'slow'] as const) {
      const d = dot({ agent: { id: 'a', name: 'n', status: 'running' }, connecting: false, heat })!;
      expect(d.classList.contains('throb')).toBe(true);
      expect(d.getAttribute('data-heat')).toBe(heat);
      expect(d.classList.contains('hmx-heat')).toBe(false);
      expect(d.classList.contains('pulse')).toBe(false);
    }
  });

  it('a quiet agent keeps its still hollow dot, no throb', () => {
    const d = dot({ agent: { id: 'a', name: 'n', status: 'running' }, connecting: false, heat: 'quiet' })!;
    expect(d.classList.contains('throb')).toBe(false);
    expect(d.classList.contains('hmx-heat')).toBe(true);
    expect(d.getAttribute('data-heat')).toBe('quiet');
  });

  it('a running command and a connecting pane keep a pulsing dot', () => {
    const cmd = dot({ agent: { id: 'a', name: 'n', status: 'running', kind: 'shell', runName: 'dev' }, connecting: false })!;
    const connecting = dot({ agent: { id: 'a', name: 'n', status: 'running' }, connecting: true, heat: 'active' })!;
    for (const d of [cmd, connecting]) {
      expect(d.classList.contains('throb')).toBe(false);
      expect(d.classList.contains('pulse')).toBe(true);
    }
  });

  it('only a running agent has heat, and it may be unknown', () => {
    const d = dot({ agent: { id: 'a', name: 'n', status: 'running' }, connecting: false, heat: null })!;
    expect(d.getAttribute('data-dot')).toBe('running');
    expect(d.hasAttribute('data-heat')).toBe(false);
    expect(d.classList.contains('hmx-heat')).toBe(false);
    for (const agent of [{ status: 'done' }, { status: 'needs_you' }, { status: 'running', kind: 'acp' as const, limitedUntil: 1 }]) {
      expect(dot({ agent: { id: 'a', name: 'n', ...agent }, connecting: false, heat: 'quiet' })!.hasAttribute('data-heat')).toBe(false);
    }
  });

  it('a running agent throbs before its heat is known', () => {
    expect(dot({ agent: { id: 'a', name: 'n', status: 'running' }, connecting: false })!.classList.contains('throb')).toBe(true);
  });

  it('claude_code_tab_has_terminal_mark_acp_does_not', () => {
    const icon = (agent: AgentDto) => {
      const f = TestBed.createComponent(Host);
      f.componentInstance.agent = agent;
      f.detectChanges();
      return f.nativeElement as HTMLElement;
    };
    const code = icon({ id: 'a', name: 'n', status: 'idle', kind: 'claude' });
    expect(code.querySelector('svg.ic-claude')).not.toBeNull();
    expect(code.querySelector('.ic-term')).not.toBeNull();
    const acp = icon({ id: 'b', name: 'n', status: 'idle', kind: 'acp' });
    expect(acp.querySelector('svg.ic-claude')).not.toBeNull();
    expect(acp.querySelector('.ic-term')).toBeNull();
    expect(acp.querySelector('.dot')).not.toBeNull();
    const shellRunningClaude = icon({ id: 'c', name: 'n', status: 'idle', kind: 'shell', claudeActive: true });
    expect(shellRunningClaude.querySelector('.ic-term')).not.toBeNull();
  });

  it('terminal_tab_wears_the_filled_tile_with_the_prompt_cut_out', () => {
    const f = TestBed.createComponent(Host);
    f.componentInstance.agent = { id: 's', name: 'zsh', status: 'idle', kind: 'shell' };
    f.detectChanges();
    const path = (f.nativeElement as HTMLElement).querySelector('svg.ic-shell path')!;
    expect(path.getAttribute('d')).toBe(TERMINAL_ICON);
    expect(path.getAttribute('fill')).toBe('currentColor');
    expect(path.getAttribute('fill-rule')).toBe('evenodd');
  });

  it('planner_tab_wears_plan_badge_not_terminal_mark', () => {
    const f = TestBed.createComponent(Host);
    f.componentInstance.agent = { id: 'p', name: 'Planning', status: 'idle', kind: 'acp', planOf: 'T-1' };
    f.detectChanges();
    const el = f.nativeElement as HTMLElement;
    expect(el.querySelector('svg.ic-claude')).not.toBeNull();
    expect(el.querySelector('.ic-plan')).not.toBeNull();
    expect(el.querySelector('.ic-term')).toBeNull();
  });

  it('grok_tab_wears_the_grok_icon', () => {
    const f = TestBed.createComponent(Host);
    f.componentInstance.agent = { id: 'g', name: 'Grok Build', status: 'idle', kind: 'acp', acpAgent: 'grok' };
    f.detectChanges();
    expect((f.nativeElement as HTMLElement).querySelector('svg.ic-grok')).not.toBeNull();
  });
  it('codex_tab_wears_the_codex_icon_not_the_claude_logo', () => {
    const f = TestBed.createComponent(Host);
    f.componentInstance.agent = { id: 'c', name: 'Codex', status: 'idle', kind: 'acp', acpAgent: 'codex' };
    f.detectChanges();
    const el: HTMLElement = f.nativeElement;
    expect(el.querySelector('svg.ic-codex')).not.toBeNull();
    expect(el.querySelector('svg.ic-claude')).toBeNull();
  });
});
