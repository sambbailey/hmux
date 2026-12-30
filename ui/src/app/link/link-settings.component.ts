import { ChangeDetectionStrategy, Component, computed, effect, inject, input, signal, untracked } from '@angular/core';
import { HmuxApi, WorkspaceDto } from '../api.service';
import { ConfirmDialogComponent } from '../confirm-dialog.component';
import { RemoteFolderDialogComponent } from '../remote-folder-dialog.component';
import { RemotesService } from '../remotes.service';
import { SelectComponent, SelectOption } from '../select.component';
import { WorkspaceStore } from '../workspace-store';
import { LinkService } from './link.service';

function errText(e: unknown): string {
  return typeof e === 'string' ? e : ((e as { message?: string })?.message ?? String(e));
}

/**
 * Settings › Board › Machines, for one of this Mac's repos: link it to the same
 * project on a remote, or unlink it and choose what happens on its own.
 */
@Component({
  selector: 'hmx-link-settings',
  imports: [ConfirmDialogComponent, RemoteFolderDialogComponent, SelectComponent],
  changeDetection: ChangeDetectionStrategy.OnPush,
  template: `
    @if (workspace(); as w) {
      <h3 class="sub">Machines</h3>
      <div class="group">
        @if (w.link; as l) {
          <div class="row">
            <div class="text">
              <div class="label">Also runs on</div>
              <div class="note"><span class="mono">{{ l.remotePath }}</span> on {{ l.remoteName }}</div>
            </div>
            <button type="button" class="hmx-gbtn" (click)="confirming.set(true)">Unlink</button>
          </div>
          <div class="row">
            <div class="text">
              <div class="label">Bring in finished work by itself</div>
              <div class="note">When your Mac is connected and nothing clashes. Off: you click Bring in.</div>
            </div>
            <button type="button" role="switch" class="switch" aria-label="Bring in finished work by itself"
              [attr.aria-checked]="l.autoBringIn" (click)="options(!l.autoBringIn, l.pushAfter)"><span></span></button>
          </div>
          <div class="row">
            <div class="text">
              <div class="label">Push {{ base() }} after bringing work in</div>
              <div class="note">Sends everything on your {{ base() }}, your own unpushed commits too. Off: nothing reaches GitHub until you push.</div>
            </div>
            <button type="button" role="switch" class="switch" [attr.aria-label]="'Push ' + base() + ' after bringing work in'"
              [attr.aria-checked]="l.pushAfter" (click)="options(l.autoBringIn, !l.pushAfter)"><span></span></button>
          </div>
        } @else {
          <div class="row">
            <div class="text">
              <div class="label">Also runs on</div>
              @if (!remotes.remotes().length) {
                <div class="note">Add a remote in Settings › Remotes first.</div>
              } @else if (!connected().length) {
                <div class="note">No remote is connected.</div>
              }
            </div>
            @if (connected().length) {
              <div class="pick">
                <hmx-select ariaLabel="Remote" [options]="connected()" [value]="remoteId()" (changed)="chosenRemote.set($event)" />
                @if (folders().length) {
                  <hmx-select ariaLabel="Workspace on the remote" [options]="folders()" [value]="folderId()" (changed)="chosenFolder.set($event)" />
                }
                <button type="button" class="hmx-gbtn" (click)="picking.set(true)">Pick a folder…</button>
                <button type="button" class="hmx-gbtn primary" [disabled]="busy() || !folderId()" (click)="link()">Link</button>
              </div>
            }
          </div>
        }
        @if (error(); as e) {
          <div class="row error" role="alert">{{ e }}</div>
        }
      </div>
      @if (picking()) {
        <hmx-remote-folder-dialog [connectionId]="remoteId()" [remoteName]="remoteName()" (cancelled)="picking.set(false)" (chosen)="add($event)" />
      }
      @if (confirming() && w.link) {
        <hmx-confirm-dialog [title]="'Unlink ' + w.link.remoteName + '?'" [body]="unlinkBody()" confirmLabel="Unlink"
          (cancelled)="confirming.set(false)" (confirmed)="unlink()" />
      }
    }
  `,
  styles: `
    :host { display: block; }
    h3.sub { margin: 20px 0 8px 2px; font-size: calc(13px * var(--text-scale, 1)); font-weight: 600; color: var(--text); }
    .group { background: var(--surface); border: 1px solid var(--hairline); border-radius: 8px; }
    .row { display: flex; flex-wrap: wrap; align-items: center; justify-content: space-between; gap: 8px 16px; min-height: 40px; box-sizing: border-box; padding: 10px 12px; }
    .row + .row { border-top: 1px solid var(--hairline); }
    .text { min-width: 0; flex: 1 1 180px; }
    .label { color: var(--text); }
    .note { margin-top: 2px; font-size: calc(12px * var(--text-scale, 1)); color: var(--text-3); overflow-wrap: anywhere; }
    .pick { display: flex; flex-wrap: wrap; justify-content: flex-end; gap: 8px; }
    .error { color: var(--danger); font-size: calc(12px * var(--text-scale, 1)); }
    .switch {
      flex: none; position: relative; width: 32px; height: 18px; padding: 0; border: none; border-radius: 9px;
      background: var(--switch-off); cursor: default; transition: background-color 120ms var(--ease);
    }
    .switch span {
      position: absolute; top: 2px; left: 2px; width: 14px; height: 14px; border-radius: 50%; background: var(--switch-knob);
      box-shadow: 0 1px 2px color-mix(in srgb, var(--shade) 40%, transparent); transition: transform 120ms var(--ease);
    }
    .switch[aria-checked='true'] { background: var(--accent-fill); }
    .switch[aria-checked='true'] span { transform: translateX(14px); }
    .switch:focus-visible { outline: 2px solid var(--accent); outline-offset: 1px; }
    @media (prefers-reduced-motion: reduce) { .switch, .switch span { transition: none; } }
  `,
})
export class LinkSettingsComponent {
  readonly workspaceId = input.required<string>();

  private readonly store = inject(WorkspaceStore);
  private readonly links = inject(LinkService);
  private readonly api = inject(HmuxApi);
  protected readonly remotes = inject(RemotesService);

  /** This Mac's repo; null for anything that cannot be linked. */
  protected readonly workspace = computed(
    () => this.store.workspaces().find((w) => w.id === this.workspaceId() && !w.connectionId && !w.isHome && w.isRepo !== false) ?? null,
  );
  protected readonly base = computed(() => this.links.state(this.workspaceId())()?.base ?? 'master');

  protected readonly connected = computed<SelectOption[]>(() =>
    this.remotes.remotes().filter((r) => this.remotes.status()[r.id]?.state === 'connected').map((r) => ({ value: r.id, label: r.name })),
  );
  protected readonly chosenRemote = signal('');
  protected readonly remoteId = computed(() => {
    const list = this.connected();
    return list.some((r) => r.value === this.chosenRemote()) ? this.chosenRemote() : (list[0]?.value ?? '');
  });
  protected readonly remoteName = computed(() => this.connected().find((r) => r.value === this.remoteId())?.label ?? '');

  private readonly candidates = signal<WorkspaceDto[]>([]);
  protected readonly folders = computed<SelectOption[]>(() => this.candidates().map((w) => ({ value: w.id, label: w.name })));
  protected readonly chosenFolder = signal('');
  protected readonly folderId = computed(() => {
    const list = this.folders();
    if (list.some((f) => f.value === this.chosenFolder())) return this.chosenFolder();
    // The twin most likely has this project's name.
    const name = this.workspace()?.name;
    return (list.find((f) => f.label === name) ?? list[0])?.value ?? '';
  });

  protected readonly error = signal<string | null>(null);
  protected readonly busy = signal(false);
  protected readonly picking = signal(false);
  protected readonly confirming = signal(false);

  protected readonly unlinkBody = computed(() => {
    const n = this.links.state(this.workspaceId())()?.tickets.length ?? 0;
    const waiting = n ? ` ${n === 1 ? '1 ticket has' : `${n} tickets have`} not been brought in.` : '';
    return `You get two workspaces again. Nothing is deleted.${waiting}`;
  });

  constructor() {
    effect(() => {
      const remote = this.remoteId();
      const unlinked = this.workspace() && !this.workspace()!.link;
      untracked(() => {
        this.candidates.set([]);
        if (remote && unlinked) void this.load(remote);
      });
    });
  }

  private async load(remoteId: string): Promise<void> {
    try {
      const list = await this.links.candidates(remoteId);
      // A slower answer for the remote chosen before is not this one's.
      if (remoteId === this.remoteId()) this.candidates.set(list.filter((w) => !w.isHome && w.isRepo !== false));
    } catch (e) {
      this.error.set(errText(e));
    }
  }

  protected async link(): Promise<void> {
    this.busy.set(true);
    await this.tried(async () => {
      // A linked workspace with something left to do shows it where a refusal would show.
      const todo = await this.links.link(this.workspaceId(), this.remoteId(), this.folderId());
      if (todo) this.error.set(todo);
    });
    this.busy.set(false);
  }

  /** A folder that isn't a workspace there yet becomes one, then it is chosen. */
  protected async add(path: string): Promise<void> {
    this.picking.set(false);
    const remoteId = this.remoteId();
    await this.tried(async () => {
      const w = await this.api.createWorkspace('', path, remoteId);
      this.candidates.update((l) => [...l.filter((x) => x.id !== w.id), { ...w, connectionId: remoteId }]);
      this.chosenFolder.set(w.id);
    });
  }

  protected async unlink(): Promise<void> {
    this.confirming.set(false);
    await this.tried(() => this.links.unlink(this.workspaceId()));
  }

  protected async options(autoBringIn: boolean, pushAfter: boolean): Promise<void> {
    await this.tried(() => this.links.options(this.workspaceId(), autoBringIn, pushAfter));
  }

  private async tried(f: () => Promise<unknown>): Promise<void> {
    this.error.set(null);
    try {
      await f();
    } catch (e) {
      this.error.set(errText(e));
    }
  }
}
