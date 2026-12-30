import { ChangeDetectionStrategy, Component, computed, inject, input } from '@angular/core';
import { LinkedService } from './linked.service';
import { ServerIconComponent } from './server-icon.component';
import { WorkspaceStore } from './workspace-store';

/**
 * Says which machine something is on, where it is a linked workspace's remote:
 * the server mark and the remote's name. Nothing anywhere else. Give it a
 * workspace or one of its tabs.
 */
@Component({
  selector: 'hmx-machine-name',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [ServerIconComponent],
  host: { '[class.none]': '!name()' },
  template: `@if (name(); as n) { <hmx-server-icon [size]="12" /><span>{{ n }}</span> }`,
  styles: `
    :host { flex: none; display: inline-flex; align-items: center; gap: 5px; min-width: 0; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-2); white-space: nowrap; }
    :host(.none) { display: none; }
  `,
})
export class MachineNameComponent {
  readonly workspaceId = input<string | null>(null);
  readonly tabId = input<string | null>(null);
  private readonly linked = inject(LinkedService);
  private readonly store = inject(WorkspaceStore);
  protected readonly name = computed(() => {
    const tab = this.tabId();
    const id = this.workspaceId() ?? (tab ? this.store.workspaceOf(tab)?.id : null);
    return id ? this.linked.machineOf(id) : null;
  });
}
