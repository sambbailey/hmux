import { ChangeDetectionStrategy, Component, OnInit, effect, inject, signal } from '@angular/core';
import { RemotesService } from '../app/remotes.service';
import { QuestionListComponent } from './question-list.component';
import { QuestionScreenComponent } from './question-screen.component';
import { Waiting } from './questions.service';
import { RemotesScreenComponent } from './remotes-screen.component';

type Screen = { at: 'list' } | { at: 'question'; w: Waiting } | { at: 'remotes'; first: boolean };

/** hmux on the iPhone: what waits on the owner, and the machines it comes from. */
@Component({
  selector: 'hmx-phone',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [QuestionListComponent, QuestionScreenComponent, RemotesScreenComponent],
  template: `
    @if (screen(); as s) {
      @switch (s.at) {
        @case ('list') { <hmx-ph-list (open)="screen.set({ at: 'question', w: $event })" (remotes)="screen.set({ at: 'remotes', first: false })" /> }
        @case ('question') { <hmx-ph-question [w]="$any(s).w" (done)="screen.set({ at: 'list' })" /> }
        @case ('remotes') { <hmx-ph-remotes [first]="$any(s).first" (done)="screen.set({ at: 'list' })" /> }
      }
    }
  `,
})
export class PhoneComponent implements OnInit {
  private readonly remotes = inject(RemotesService);
  /** Null until the saved machines are read. */
  protected readonly screen = signal<Screen | null>(null);

  constructor() {
    // The list is known well before its machines are connected.
    effect(() => {
      if (this.remotes.remotes().length && !this.screen()) this.screen.set({ at: 'list' });
    });
  }

  async ngOnInit(): Promise<void> {
    await this.remotes.init();
    if (!this.screen() && !this.remotes.remotes().length) this.screen.set({ at: 'remotes', first: true });
  }
}
