import { ChangeDetectionStrategy, Component, computed, inject } from '@angular/core';
import { VoiceService } from './voice.service';
import { voiceBars, voiceClock } from './voice';

/**
 * The live-text bar over the bottom of a terminal pane while you dictate into
 * it. Nothing reaches the terminal until you let go: a pty can't un-type.
 */
@Component({
  selector: 'hmx-voice-bar',
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    <span class="hmx-rec-dot"></span>
    <div class="txt" aria-live="polite">
      <span class="settled">{{ voice.settled() }}</span>
      @if (voice.volatile()) {
        <span class="volatile"> {{ voice.volatile() }}</span>
      }
    </div>
    <div class="meta">
      <span class="hmx-wave" aria-hidden="true">
        @for (h of bars(); track $index) {
          <i [style.height.px]="h"></i>
        }
      </span>
      <span class="clock">{{ clock() }}</span>
    </div>
  `,
  styles: `
    :host {
      position: absolute; left: 12px; right: 12px; bottom: 12px; z-index: 5; display: flex; align-items: flex-start; gap: 10px;
      padding: 10px 12px; border-radius: 10px; background: var(--pop-bg); border: 1px solid var(--border); box-shadow: var(--shadow-pop);
      font: calc(12.5px * var(--text-scale, 1)) / 1.45 var(--font-sans); color: var(--text); animation: hmx-pop-up 140ms var(--ease);
    }
    .hmx-rec-dot { margin-top: 5px; }
    .txt { flex: 1; min-width: 0; overflow-wrap: anywhere; }
    .volatile { color: var(--text-3); }
    .meta { flex: none; display: flex; flex-direction: column; align-items: flex-end; gap: 4px; }
    .clock { font-family: var(--font-mono); font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    @media (prefers-reduced-motion: reduce) { :host { animation: none; } }
  `,
})
export class VoiceBarComponent {
  protected readonly voice = inject(VoiceService);
  protected readonly clock = computed(() => voiceClock(this.voice.elapsedMs()));
  protected readonly bars = computed(() => voiceBars(this.voice.level()));
}
