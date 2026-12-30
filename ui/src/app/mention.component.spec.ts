import { Component, signal } from '@angular/core';
import { TestBed } from '@angular/core/testing';
import { AgentDto } from './api.service';
import { MentionComponent, MentionTextComponent } from './mention.component';
import { mentionLink, shownText } from './mentions';
import { WorkspaceStore } from './workspace-store';

const board = { id: 'a1', name: 'Fix board', status: 'idle', kind: 'acp' } as AgentDto;

@Component({
  imports: [MentionComponent, MentionTextComponent],
  template: `<hmx-mention ref="agent:a1/Fix board" name="Fix board" [removable]="true" (removed)="removed = removed + 1" />
    <hmx-mention ref="agent:gone/Old" name="Old" />
    <hmx-mention-text [text]="text()" [among]="[board]" />`,
})
class Host {
  readonly board = board;
  text = signal(`ask ${mentionLink('/d/chats/1760000000000000000/Fix board')} about ${mentionLink('/r/a.ts')}? ok\n  then`);
  removed = 0;
}

describe('mention chips', () => {
  async function setup() {
    TestBed.configureTestingModule({ providers: [{ provide: WorkspaceStore, useValue: { agentById: (id: string) => (id === 'a1' ? board : null) } }] });
    const f = TestBed.createComponent(Host);
    f.detectChanges();
    await f.whenStable();
    return { f, el: f.nativeElement as HTMLElement };
  }

  it('shows a live agent with its icon and dot, a closed one by name only', async () => {
    const { el } = await setup();
    const [live, closed] = [...el.querySelectorAll(':scope > hmx-mention')];
    expect(live.querySelector('hmx-agent-icon .dot')).not.toBeNull();
    expect(live.getAttribute('title')).toBe('Fix board');
    expect(closed.querySelector('.ic')).toBeNull();
    expect(closed.textContent).toBe('Old');
  });

  it('× removes', async () => {
    const { f, el } = await setup();
    el.querySelector<HTMLButtonElement>('button[aria-label="Remove Fix board"]')!.click();
    expect(f.componentInstance.removed).toBe(1);
  });

  it('draws a text with its chips and adds nothing to it', async () => {
    const { f, el } = await setup();
    const text = el.querySelector('hmx-mention-text')!;
    expect(text.textContent).toBe(shownText(f.componentInstance.text()));
    const chips = [...text.querySelectorAll('hmx-mention')];
    expect(chips.length).toBe(2);
    // The copy finds its agent among those given; the file shows its path.
    expect(chips[0].querySelector('hmx-agent-icon')).not.toBeNull();
    expect(chips[1].querySelector('hmx-file-icon')).not.toBeNull();
    expect(chips[1].getAttribute('title')).toBe('/r/a.ts');
    expect(chips[1].parentElement!.textContent).toBe('a.ts?');
  });
});
