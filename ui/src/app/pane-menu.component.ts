import { isClaudeTab } from './harness';
import { ChangeDetectionStrategy, Component, ElementRef, computed, effect, inject, input, signal, viewChild } from '@angular/core';
import { AgentDto, AuthStatus, HmuxApi } from './api.service';
import { ClaudeHere } from './claude-here.service';
import { PaneActions } from './pane-actions.service';
import { PickerShortcuts } from './picker-shortcuts.service';
import type { PickerCategory } from './picker-cycle';
import { showsModel } from './model';
import { showsEffort } from './effort';
import { LinkAgentMenuComponent } from './term-link/link-agent-menu.component';
import { TermLinks, isPlainTerminal } from './term-link/term-link-store';

type RowId = 'link' | 'drive' | 'guide' | 'login' | 'logout' | 'model' | 'thought_level' | 'mode' | 'rename' | 'reload' | 'restart' | 'stop' | 'remove';

interface Row {
  id: RowId;
  label: string;
  value?: string;
  hint?: string;
  danger?: boolean;
  enabled: boolean;
}

/** Effort as Claude Code reports it ("high") → "High". */
function cap(s: string | null | undefined): string | undefined {
  return s ? s.charAt(0).toUpperCase() + s.slice(1) : undefined;
}

/**
 * The ⋯ at the top-right corner of an agent pane (end of its status line):
 * the Claude account, Model / Effort / Mode, then Rename, Reload or Restart,
 * Stop and Remove. Claude chats, Claude Code tabs and Terminal tabs share it;
 * a Terminal has only the agent rows. Mock: docs/design/agent-more-menu-mock.html (A).
 */
@Component({
  selector: 'hmx-pane-menu',
  changeDetection: ChangeDetectionStrategy.OnPush,
  imports: [LinkAgentMenuComponent],
  host: { '(document:pointerdown)': 'onOutside($event)' },
  template: `
    <button
      #btn
      type="button"
      class="more"
      aria-label="More actions"
      title="More actions"
      aria-haspopup="menu"
      [attr.aria-expanded]="open() || linking()"
      (click)="toggle()"
    >
      <svg width="14" height="14" viewBox="0 0 14 14" aria-hidden="true"><circle cx="2.5" cy="7" r="1.15" fill="currentColor"/><circle cx="7" cy="7" r="1.15" fill="currentColor"/><circle cx="11.5" cy="7" r="1.15" fill="currentColor"/></svg>
    </button>
    @if (linking()) {
      <hmx-link-agent-menu [agent]="agent()" (closed)="linkDone($event)" />
    }
    @if (open()) {
      <div #pop class="hmx-pop pm" role="menu" aria-label="Agent actions" (keydown)="onKey($event)">
        @if (card()) {
          <div class="acct">
            <span class="av" aria-hidden="true">{{ initial() }}</span>
            <span class="who">
              <span class="em">{{ acctName() }}</span>
              @if (acctOrg(); as o) {
                <span class="org">{{ o }}</span>
              }
            </span>
          </div>
        }
        @for (g of groups(); track $index; let first = $first) {
          @if (!first || card()) {
            <div class="sep" role="separator"></div>
          }
          @for (r of g; track r.id) {
            <button type="button" role="menuitem" class="mi" [class.danger]="r.danger" [disabled]="!r.enabled" (click)="pick(r.id)">
              <svg class="ic" viewBox="0 0 16 16" aria-hidden="true">
                @switch (r.id) {
                  @case ('login') { <circle cx="8" cy="5.5" r="2.7"/><path d="M2.8 13.5c.8-2.4 2.8-3.6 5.2-3.6s4.4 1.2 5.2 3.6"/> }
                  @case ('logout') { <path d="M6 3H3.5v10H6M10 5l3 3-3 3M13 8H6.5"/> }
                  @case ('model') { <path d="M8 1.8 13.5 5v6L8 14.2 2.5 11V5z"/><path d="M2.5 5 8 8.2 13.5 5M8 8.2v6"/> }
                  @case ('thought_level') { <path d="M2.5 13.5V10M6.2 13.5V7.5M9.8 13.5V5M13.5 13.5V2.5"/> }
                  @case ('mode') { <rect x="2" y="4.5" width="12" height="7" rx="3.5"/><circle cx="10.5" cy="8" r="1.8"/> }
                  @case ('link') { <path d="M6.8 9.2a2.6 2.6 0 0 0 3.7 0l2-2a2.6 2.6 0 0 0-3.7-3.7l-.7.7M9.2 6.8a2.6 2.6 0 0 0-3.7 0l-2 2a2.6 2.6 0 0 0 3.7 3.7l.7-.7"/> }
                  @case ('drive') { <path d="M2 4.5h12v7H2zM5 9h6M4.8 7h.01M8 7h.01M11.2 7h.01"/> }
                  @case ('guide') { <path d="M1.8 8S4 3.8 8 3.8 14.2 8 14.2 8 12 12.2 8 12.2 1.8 8 1.8 8z"/><circle cx="8" cy="8" r="1.8"/> }
                  @case ('rename') { <path d="M10.5 2.5 13.5 5.5 6 13H3v-3z"/> }
                  @case ('stop') { <rect x="3.5" y="3.5" width="9" height="9" rx="2"/> }
                  @case ('remove') { <path d="M3 4.5h10M6.5 4.5V3h3v1.5M4.5 4.5l.6 8.5h5.8l.6-8.5"/> }
                  @default { <path d="M13 8a5 5 0 1 1-1.6-3.7"/><path d="M13 2.5v3h-3"/> }
                }
              </svg>
              <span class="t">{{ r.label }}</span>
              @if (r.value) {
                <span class="v">{{ r.value }}</span>
              }
              @if (r.hint) {
                <span class="k mono">{{ r.hint }}</span>
              }
            </button>
          }
        }
      </div>
    }
  `,
  styles: [
    `
      :host { position: relative; flex: none; display: flex; align-items: center; margin-right: -6px; }
      .more { width: 26px; height: 26px; display: inline-flex; align-items: center; justify-content: center; padding: 0; border: 0; border-radius: 6px; background: transparent; color: var(--text-3); }
      .more:hover, .more[aria-expanded='true'] { background: var(--hover); color: var(--text); }
      .pm { position: absolute; top: calc(100% + 4px); right: 0; z-index: 40; width: 260px; padding: 4px; display: flex; flex-direction: column; white-space: nowrap; }
      .acct { display: flex; align-items: center; gap: 10px; padding: 8px; }
      .av { flex: none; width: 26px; height: 26px; border-radius: 50%; display: grid; place-items: center; background: var(--hover-strong); color: var(--text-2); font-size: calc(11px * var(--text-scale, 1)); font-weight: 600; }
      .who { flex: 1; min-width: 0; display: flex; flex-direction: column; }
      .em, .org { overflow: hidden; text-overflow: ellipsis; }
      .em { font-size: calc(12.5px * var(--text-scale, 1)); color: var(--text); }
      .org { font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
      .sep { height: 1px; margin: 4px 6px; background: var(--hairline); }
      .mi {
        display: flex; align-items: center; gap: 8px; width: 100%; height: 28px; padding: 0 8px; box-sizing: border-box;
        border: 0; border-radius: 6px; background: transparent; text-align: left; cursor: default;
        font: inherit; font-size: calc(12.5px * var(--text-scale, 1)); color: var(--text-2);
      }
      .mi:hover:not(:disabled), .mi:focus-visible { background: var(--row-active); color: var(--text); outline: none; }
      .mi:disabled { color: var(--text-3); opacity: 0.55; }
      .mi.danger { color: var(--danger); }
      .ic { flex: none; width: 14px; height: 14px; fill: none; stroke: currentColor; stroke-width: 1.6; stroke-linecap: round; stroke-linejoin: round; color: var(--text-3); }
      .mi:hover:not(:disabled) .ic, .mi:focus-visible .ic { color: var(--text-2); }
      .mi.danger .ic { color: var(--danger); }
      .t { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; }
      .v { flex: 0 1 auto; min-width: 0; overflow: hidden; text-overflow: ellipsis; font-size: calc(11.5px * var(--text-scale, 1)); color: var(--text-3); }
      .k { flex: none; font-size: calc(11px * var(--text-scale, 1)); color: var(--text-3); }
    `,
  ],
})
export class PaneMenuComponent {
  private readonly api = inject(HmuxApi);
  private readonly menus = inject(PaneActions);
  private readonly pickers = inject(PickerShortcuts);
  private readonly host = inject<ElementRef<HTMLElement>>(ElementRef);
  private readonly btn = viewChild<ElementRef<HTMLButtonElement>>('btn');
  private readonly pop = viewChild<ElementRef<HTMLElement>>('pop');

  readonly agent = input.required<AgentDto>();

  /** A linked terminal whose status line has no room for Drive and Guide. */
  readonly mode = input(false);
  private readonly links = inject(TermLinks);

  protected readonly open = signal(false);
  /** The agents to link to show in the menu's place. */
  protected readonly linking = signal(false);
  private readonly auth = signal<AuthStatus | null>(null);
  /** An account action in flight: its rows are disabled. */
  private readonly acting = signal(false);

  /** Claude chat (not Codex or Grok). */
  private readonly chat = computed(() => isClaudeTab(this.agent()));
  /** Claude Code in a terminal tab. */
  private readonly code = computed(() => this.agent().kind !== 'acp' && showsModel(this.agent()));
  private readonly claudeHere = inject(ClaudeHere);
  /** The other Mac the tab's Claude runs on: its account is not ours to change. */
  private readonly elsewhere = computed(() => this.claudeHere.elsewhere(this.agent()));
  protected readonly card = computed(() => this.chat() || this.code());
  /** The Claude account rows: Claude chats and Claude Code tabs share one login. */
  private readonly account = computed(() => this.card() && !this.elsewhere());

  protected readonly acctName = computed(() => {
    if (this.elsewhere()) return `Runs on ${this.elsewhere()}`;
    const a = this.auth();
    if (!a) return 'Checking account…';
    if (!a.loggedIn) return 'Not logged in';
    return a.email ?? 'Logged in';
  });
  protected readonly acctOrg = computed(() => {
    if (this.elsewhere()) return "Uses that Mac's Claude account";
    const a = this.auth();
    return a?.loggedIn ? [a.orgName, a.plan].filter((p): p is string => !!p).join(' · ') || null : null;
  });
  protected readonly initial = computed(() => {
    const a = this.auth();
    if (this.elsewhere()) return this.elsewhere()!.charAt(0).toUpperCase();
    return a?.loggedIn && a.email ? a.email.charAt(0).toUpperCase() : '?';
  });

  protected readonly groups = computed<Row[][]>(() => {
    const a = this.agent();
    const auth = this.auth();
    const busy = this.acting();
    const out: Row[][] = [];
    if (this.account()) {
      out.push([
        { id: 'login', label: auth?.loggedIn ? 'Switch Account…' : 'Log In…', enabled: !busy },
        { id: 'logout', label: 'Log Out', enabled: !busy && !!auth?.loggedIn },
      ]);
    }
    const config: Row[] = [];
    if (this.chat() || this.code()) config.push({ id: 'model', label: 'Model', value: a.model ?? undefined, hint: this.chat() ? '⌥P' : undefined, enabled: true });
    if (this.chat() || (this.code() && showsEffort(a))) config.push({ id: 'thought_level', label: 'Effort', value: cap(a.effort), hint: this.chat() ? '⌥E' : undefined, enabled: true });
    if (this.chat()) config.push({ id: 'mode', label: 'Mode', hint: '⌥M', enabled: true });
    if (config.length) out.push(config);
    const link: Row[] = [];
    if (a.link && this.mode()) {
      link.push({ id: 'drive', label: 'Drive', value: a.link.guide ? undefined : '✓', enabled: true }, { id: 'guide', label: 'Guide', value: a.link.guide ? '✓' : undefined, enabled: true });
    }
    if (a.link) link.push({ id: 'link', label: 'Linked to', value: a.link.name, enabled: true });
    else if (this.links.offers(a)) link.push({ id: 'link', label: 'Link to agent…', enabled: true });
    if (link.length) out.push(link);
    out.push([
      { id: 'rename', label: 'Rename…', enabled: true },
      a.kind === 'acp'
        ? { id: 'reload', label: 'Reload Agent', enabled: true }
        : { id: 'restart', label: 'Restart', hint: '⌘R', enabled: true },
      { id: 'stop', label: 'Stop', enabled: a.status !== 'stopped' },
    ]);
    out.push([{ id: 'remove', label: 'Remove Agent', danger: true, enabled: true }]);
    return out;
  });

  constructor() {
    // Focus the first row when the menu opens.
    effect(() => {
      const el = this.pop()?.nativeElement;
      if (el) queueMicrotask(() => el.querySelector<HTMLButtonElement>('.mi:not(:disabled)')?.focus({ preventScroll: true }));
    });
  }

  protected toggle(): void {
    if (this.open()) return this.close(true);
    if (this.account()) void this.refreshAuth();
    if (isPlainTerminal(this.agent())) void this.links.ask(this.agent());
    this.open.set(true);
  }

  private close(refocus: boolean): void {
    this.open.set(false);
    if (refocus) this.btn()?.nativeElement.focus({ preventScroll: true });
  }

  protected linkDone(refocus: boolean): void {
    this.linking.set(false);
    if (refocus) this.btn()?.nativeElement.focus({ preventScroll: true });
  }

  protected onOutside(e: Event): void {
    if (this.open() && !this.host.nativeElement.contains(e.target as Node)) this.close(false);
  }

  protected onKey(e: KeyboardEvent): void {
    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      return this.close(true);
    }
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp' && e.key !== 'Home' && e.key !== 'End') return;
    e.preventDefault();
    const rows = [...(this.pop()?.nativeElement.querySelectorAll<HTMLButtonElement>('.mi:not(:disabled)') ?? [])];
    if (!rows.length) return;
    const i = rows.indexOf(document.activeElement as HTMLButtonElement);
    const next = e.key === 'Home' ? 0 : e.key === 'End' ? rows.length - 1 : e.key === 'ArrowDown' ? Math.min(i + 1, rows.length - 1) : Math.max(i - 1, 0);
    rows[next].focus({ preventScroll: true });
  }

  private async refreshAuth(): Promise<void> {
    try {
      this.auth.set(await this.api.authStatus());
    } catch {
      /* keep the last known account */
    }
  }

  protected async pick(id: RowId): Promise<void> {
    this.close(id === 'login' || id === 'logout' || id === 'reload');
    const agent = this.agent();
    switch (id) {
      case 'model':
      case 'thought_level':
      case 'mode':
        return this.pickers.ask(agent.id, id as PickerCategory);
      case 'link':
        return this.linking.set(true);
      case 'drive':
      case 'guide':
        if (agent.link?.guide !== (id === 'guide')) await this.links.run((api) => api.setTerminalGuide(agent.id, id === 'guide'));
        return;
      case 'login':
      case 'logout':
        return this.runAccount(id, agent);
      default:
        return this.menus.act(id, agent);
    }
  }

  private async runAccount(id: 'login' | 'logout', agent: AgentDto): Promise<void> {
    if (this.acting()) return;
    this.acting.set(true);
    try {
      if (id === 'login') {
        const r = await this.api.authLogin();
        if (r.type === 'needs_terminal') this.menus.act('login-terminal', agent);
      } else {
        await this.api.authLogout();
      }
    } catch (e) {
      this.menus.act(id === 'login' ? 'login-failed' : 'logout-failed', agent, e);
    } finally {
      this.acting.set(false);
    }
    await this.refreshAuth();
  }
}
