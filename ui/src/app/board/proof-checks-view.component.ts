import { ChangeDetectionStrategy, Component, computed, inject, input, output, signal } from '@angular/core';
import { HmuxApi, ProofCheckDto } from '../api.service';

const key = (c: ProofCheckDto) => `${c.proofId}:${c.index}`;

/** What a machine couldn't judge, across the workspace's tickets. */
@Component({
  selector: 'hmx-proof-checks-view',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (error(); as e) { <div class="error" role="alert">{{ e }}</div> }
    @for (c of shown(); track key(c)) {
      <div class="look">
        <span class="mono id">T-{{ c.ticketId }}</span>
        <div class="what">
          <div>{{ c.text }}</div>
          <div class="saw">{{ c.result === 'needs_mac' ? 'Needs a Mac' : 'Needs you' }} · {{ c.saw }}</div>
        </div>
        <div class="acts">
          @if (!c.deleted) { <button type="button" class="hmx-gbtn" (click)="openTicket.emit(c.ticketId)">Open</button> }
          <button type="button" class="hmx-gbtn" [disabled]="busy()" (click)="followUp(c)">Follow up…</button>
          <button type="button" class="hmx-gbtn primary" (click)="looksRight(c)">Looks right</button>
        </div>
      </div>
    } @empty {
      <p class="none">Nothing to check.</p>
    }
  `,
  styles: `
    :host { display: block; min-height: 0; overflow-y: auto; container-type: inline-size; }
    .look { display: grid; grid-template-columns: 44px minmax(0, 1fr) auto; gap: 4px 12px; align-items: center; padding: 10px 16px; border-bottom: 1px solid var(--hairline); }
    .id { color: var(--text-3); }
    .what { overflow-wrap: anywhere; }
    .saw { color: var(--text-2); font-size: calc(12px * var(--text-scale, 1)); }
    .acts { display: flex; gap: 6px; }
    .none { margin: 0; padding: 16px; color: var(--text-3); }
    .error { padding: 10px 16px; color: var(--danger); }
    @container (max-width: 700px) {
      .look { grid-template-columns: 44px minmax(0, 1fr); }
      .acts { grid-column: 2; flex-wrap: wrap; }
    }
  `,
})
export class ProofChecksViewComponent {
  private readonly api = inject(HmuxApi);
  readonly workspaceId = input.required<string>();
  readonly checks = input.required<ProofCheckDto[]>();
  readonly openTicket = output<number>();
  /** Something was marked looked at: the list is out of date. */
  readonly changed = output<void>();

  protected readonly key = key;
  /** Marked here and not yet gone from the list. */
  private readonly gone = signal<ReadonlySet<string>>(new Set());
  protected readonly shown = computed(() => this.checks().filter((c) => !this.gone().has(key(c))));
  protected readonly busy = signal(false);
  protected readonly error = signal('');

  protected async looksRight(c: ProofCheckDto): Promise<void> {
    this.error.set('');
    this.hide(c, true);
    try {
      await this.api.ticketProofLooked(this.workspaceId(), c.proofId, c.index);
      this.changed.emit();
    } catch (e) {
      this.hide(c, false);
      this.error.set(e instanceof Error ? e.message : String(e));
    }
  }

  protected async followUp(c: ProofCheckDto): Promise<void> {
    this.busy.set(true);
    this.error.set('');
    try {
      const t = await this.api.ticketCreate(this.workspaceId(), `Follow up on T-${c.ticketId}: ${c.text}`, c.saw, '', [], true);
      await this.looksRight(c);
      this.openTicket.emit(t.id);
    } catch (e) {
      this.error.set(e instanceof Error ? e.message : String(e));
    } finally {
      this.busy.set(false);
    }
  }

  private hide(c: ProofCheckDto, on: boolean): void {
    this.gone.update((s) => {
      const n = new Set(s);
      if (on) n.add(key(c));
      else n.delete(key(c));
      return n;
    });
  }
}
