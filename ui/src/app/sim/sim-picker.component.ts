import { ChangeDetectionStrategy, Component, computed, effect, inject, input, output, untracked } from '@angular/core';
import { HmuxApi, SimDeviceDto, SimTabDto } from '../api.service';
import { WorkspaceStore } from '../workspace-store';
import { SimMenu } from './sim-menu';
import { SimStore } from './sim-store';

const byRunning = (a: SimDeviceDto, b: SimDeviceDto) => Number(b.state === 'on') - Number(a.state === 'on');

/** The device's name in its pane, and the simulators to show instead. Mock: `docs/design/simulator-settings-mock.html`. */
@Component({
  selector: 'hmx-sim-picker',
  changeDetection: ChangeDetectionStrategy.OnPush,
  host: { class: 'hmx-sim-menu' },
  template: `
    <button #btn type="button" class="dev" title="Choose a simulator" aria-haspopup="menu" [attr.aria-expanded]="open()" (click)="toggle()">
      <span class="dot" [class.on]="current()?.state === 'on'"></span>
      <span class="nm">{{ tab().name }}</span>
      <svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M4 6l4 4 4-4" /></svg>
    </button>
    @if (open()) {
      <div #pop class="hmx-pop" role="menu" aria-label="Simulators" (keydown)="onKey($event)">
        @if (own().length) {
          <div class="hd">{{ workspace()?.name }}</div>
        }
        @for (d of own(); track d.udid) {
          <button type="button" role="menuitem" class="mi" [class.on]="d.udid === tab().udid" (click)="choose(d)">
            <span class="dot" [class.on]="d.state === 'on'"></span><span class="nm">{{ d.name }}</span>&ngsp;<span class="v mono">{{ d.os }}</span>
          </button>
        }
        @if (own().length && others().length) {
          <div class="sep" role="separator"></div>
          <div class="hd">Other simulators</div>
        }
        @for (d of others(); track d.udid) {
          <div class="with-add">
            <button type="button" role="menuitem" class="mi" [class.on]="d.udid === tab().udid" (click)="choose(d)">
              <span class="dot" [class.on]="d.state === 'on'"></span><span class="nm">{{ d.name }}</span>&ngsp;<span class="v mono">{{ d.os }}</span>
            </button>
            @if (ticked()) {
              <button type="button" class="add" [attr.aria-label]="'Add ' + d.name + ' to ' + workspace()?.name" title="Add to this workspace's simulators" (click)="add(d)">Add</button>
            }
          </div>
        }
        <div class="sep" role="separator"></div>
        <button type="button" role="menuitem" class="mi" (click)="close(); sims.settings$.next()">Simulator settings…</button>
      </div>
    }
  `,
})
export class SimPickerComponent extends SimMenu {
  private readonly api = inject(HmuxApi);
  protected readonly sims = inject(SimStore);
  readonly tab = input.required<SimTabDto>();
  readonly failed = output<string>();

  protected readonly workspace = inject(WorkspaceStore).workspace;
  protected readonly current = computed(() => this.sims.device(this.tab().udid));
  private readonly allowed = computed(() => new Set((this.workspace()?.simChoice?.allowed ?? []).map((a) => a.udid)));
  /** The workspace has simulators of its own; otherwise it uses any. */
  protected readonly ticked = computed(() => this.allowed().size > 0);
  protected readonly own = computed(() => this.sims.devices().filter((d) => this.allowed().has(d.udid)).sort(byRunning));
  protected readonly others = computed(() => this.sims.devices().filter((d) => !this.allowed().has(d.udid)).sort(byRunning));

  constructor() {
    super();
    // One may have been added or deleted since the last look.
    effect(() => {
      if (this.open()) untracked(() => void this.sims.refresh());
    });
  }

  protected choose(d: SimDeviceDto): void {
    this.close(true);
    if (d.udid === this.tab().udid) return;
    const there = this.workspace()?.sims?.find((s) => s.udid === d.udid);
    if (there) this.sims.show$.next(there.id);
    else this.api.switchSimulator(this.tab().id, d.udid).catch((e: unknown) => this.failed.emit(String(e)));
  }

  protected add(d: SimDeviceDto): void {
    const w = this.workspace();
    if (!w?.simChoice) return;
    const allowed = [...w.simChoice.allowed, { udid: d.udid, name: d.name }];
    this.api.setSimulatorChoice(w.id, { ...w.simChoice, allowed }).catch((e: unknown) => this.failed.emit(String(e)));
  }
}
