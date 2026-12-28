import { TestBed } from '@angular/core/testing';
import { AgentDto } from './api.service';
import { CommandEndComponent } from './command-end.component';
import { AgentIconComponent } from './agent-icon.component';
import { commandState, tabStatusLabel } from './status';
import { COMMAND_ICON } from './terminal-icon';

const tab = (over: Partial<AgentDto> = {}): AgentDto => ({ id: 'a', name: 'api', kind: 'shell', status: 'stopped', runName: 'api', ...over });

describe('command tabs', () => {
  it('a command is running, done, failed or stopped', () => {
    expect(commandState(tab({ status: 'idle' }))).toBe('running');
    expect(commandState(tab({ runEnd: { code: 0, tookMs: 1 } }))).toBe('done');
    expect(commandState(tab({ runEnd: { code: 139, tookMs: 1 } }))).toBe('failed');
    for (const code of [130, 143]) expect(commandState(tab({ runEnd: { code, tookMs: 1 } }))).toBe('stopped');
    expect(commandState(tab())).toBe('stopped');
    expect(commandState(tab({ runName: undefined }))).toBeNull();
    expect(commandState(tab({ status: 'running', claudeActive: true }))).toBeNull();
    expect(tabStatusLabel(tab({ runName: undefined, status: 'idle' }))).toBe('Terminal');
  });

  it('the end line says how it ended and runs it again', () => {
    const f = TestBed.createComponent(CommandEndComponent);
    const text = () => (f.nativeElement as HTMLElement).textContent!.replace(/\s+/g, ' ').trim();
    f.componentRef.setInput('agent', tab({ runEnd: { code: 0, tookMs: 42_000 } }));
    f.detectChanges();
    expect(text()).toMatch(/^Done ?42s Run again$/);
    f.componentRef.setInput('agent', tab({ runEnd: { code: 1, tookMs: 3_000 } }));
    f.detectChanges();
    expect(text()).toMatch(/^Failed ?exit 1 · 3s Run again$/);
    let again = 0;
    f.componentInstance.again.subscribe(() => again++);
    (f.nativeElement as HTMLElement).querySelector('button')!.click();
    expect(again).toBe(1);
  });

  it('the icon is the bolt window, its dot follows the command', () => {
    const f = TestBed.createComponent(AgentIconComponent);
    const dot = (a: AgentDto) => {
      f.componentRef.setInput('agent', a);
      f.detectChanges();
      return (f.nativeElement as HTMLElement).querySelector('.dot')!.getAttribute('data-dot');
    };
    expect(dot(tab({ status: 'idle' }))).toBe('running');
    expect((f.nativeElement as HTMLElement).querySelector('path')!.getAttribute('d')).toBe(COMMAND_ICON);
    expect(dot(tab({ runEnd: { code: 0, tookMs: 1 } }))).toBe('done');
    expect(dot(tab({ runEnd: { code: 2, tookMs: 1 } }))).toBe('stopped');
  });
});
