import { ChangeDetectionStrategy, Component, computed, inject, input } from '@angular/core';
import { HmuxApi } from './api.service';
import { VoiceService } from './voice.service';

/** Shape of the five level bars: the middle one tallest. */
const BAR_WEIGHTS = [0.45, 0.8, 1, 0.7, 0.5];
const MIC_SETTINGS = 'x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone';

/** Elapsed ms as m:ss. */
export function voiceClock(ms: number): string {
  const s = Math.floor(ms / 1000);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
}

/**
 * The mic pill in a Claude tab's footer: click (or hold ⌥Space in the box)
 * to dictate. While this tab records it fills and shows a red dot, a level
 * meter and a timer.
 */
@Component({
  selector: 'hmx-voice-pill',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (voice.supported()) {
      @if (voice.blocked() && !mine()) {
        <button type="button" class="hmx-pill blocked" title="Allow hmux in System Settings › Privacy & Security › Microphone" (click)="openSettings()">
          <svg class="mic" viewBox="0 0 12 12" aria-hidden="true"><path d="M6 1.2a1.6 1.6 0 0 0-1.6 1.6v3a1.6 1.6 0 0 0 3.2 0v-3A1.6 1.6 0 0 0 6 1.2ZM3 5.6a3 3 0 0 0 6 0M6 8.6v2.2M2 2l8 8" /></svg>
          Mic blocked
        </button>
      } @else {
        <button type="button" class="hmx-pill" [class.rec]="mine()" [attr.aria-pressed]="mine()" title="Dictate (hold ⌥Space)" aria-label="Dictate" (click)="toggle()">
          @if (mine()) {
            <span class="hmx-rec-dot"></span>
            <span class="hmx-wave" aria-hidden="true">
              @for (h of bars(); track $index) {
                <i [style.height.px]="h"></i>
              }
            </span>
            <span class="mono">{{ clock() }}</span>
          } @else {
            <svg class="mic" viewBox="0 0 12 12" aria-hidden="true"><path d="M6 1.2a1.6 1.6 0 0 0-1.6 1.6v3a1.6 1.6 0 0 0 3.2 0v-3A1.6 1.6 0 0 0 6 1.2ZM3 5.6a3 3 0 0 0 6 0M6 8.6v2.2" /></svg>
          }
        </button>
      }
    }
  `,
  styles: `
    :host { display: contents; }
    .hmx-pill { gap: 8px; }
    .mic { width: 12px; height: 12px; fill: none; stroke: currentColor; stroke-width: 1.6; stroke-linecap: round; stroke-linejoin: round; }
    .rec { background: var(--hover-strong); border-color: var(--field-border); color: var(--text); }
    .rec .mono { font-family: var(--font-mono); font-size: calc(11px * var(--text-scale, 1)); color: var(--text-2); }
  `,
})
export class VoicePillComponent {
  readonly agentId = input.required<string>();
  protected readonly voice = inject(VoiceService);
  private readonly api = inject(HmuxApi);

  protected readonly mine = computed(() => this.voice.phase() !== 'idle' && this.voice.ownerId() === this.agentId());
  protected readonly clock = computed(() => voiceClock(this.voice.elapsedMs()));
  protected readonly bars = computed(() => BAR_WEIGHTS.map((w) => 3 + Math.round(11 * w * this.voice.level())));

  protected toggle(): void {
    if (this.mine()) this.voice.stop();
    else void this.voice.start(this.agentId());
  }

  protected openSettings(): void {
    void this.api.openUrl(MIC_SETTINGS);
  }
}
