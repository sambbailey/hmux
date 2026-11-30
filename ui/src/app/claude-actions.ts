import type { AcpCommand, AuthStatus } from './api.service';
import type { MenuRow, MenuSection } from './command-menu.component';

export type ClaudeActionId = 'login' | 'logout' | 'reload';

export interface ClaudeAction {
  id: ClaudeActionId;
  label: (auth: AuthStatus | null) => string;
  section: 'Account' | 'Agent';
  /** Name typed after `/` in the Claude tab; absent = menu-only action. */
  slash?: string;
  description: string;
  enabled: (auth: AuthStatus | null) => boolean;
}

/** Actions hmux owns, shown in the `⋯` menu and, where `slash` is set, the `/` menu. */
export const CLAUDE_ACTIONS: ClaudeAction[] = [
  {
    id: 'login',
    label: (auth) => (auth?.loggedIn ? 'Switch Account…' : 'Log In…'),
    section: 'Account',
    slash: 'login',
    description: 'Log in or switch Claude account',
    enabled: () => true,
  },
  {
    id: 'logout',
    label: () => 'Log Out',
    section: 'Account',
    slash: 'logout',
    description: 'Log out of Claude',
    enabled: (auth) => !!auth?.loggedIn,
  },
  {
    id: 'reload',
    label: () => 'Reload Agent',
    section: 'Agent',
    description: 'Restart Claude and reload this conversation',
    enabled: () => true,
  },
];

export function accountLine(auth: AuthStatus | null): string {
  if (!auth) return 'Checking account…';
  if (!auth.loggedIn) return 'Not logged in';
  const parts = [auth.email, auth.orgName ?? auth.plan].filter((p): p is string => !!p);
  return parts.length ? parts.join(' · ') : 'Logged in';
}

export function actionsMenu(auth: AuthStatus | null): MenuSection[] {
  const row = (a: ClaudeAction): MenuRow => ({
    id: `action:${a.id}`,
    label: a.label(auth),
    enabled: a.enabled(auth),
  });
  return [
    {
      heading: 'Account',
      note: accountLine(auth),
      rows: CLAUDE_ACTIONS.filter((a) => a.section === 'Account').map(row),
    },
    {
      heading: 'Agent',
      rows: CLAUDE_ACTIONS.filter((a) => a.section === 'Agent').map(row),
    },
  ];
}

/** Prefix matches first, then substring matches; source order within each. */
function rankRows(items: { name: string; row: MenuRow }[], query: string): MenuRow[] {
  const prefix: MenuRow[] = [];
  const substring: MenuRow[] = [];
  for (const { name, row } of items) {
    const n = name.toLowerCase();
    if (n.startsWith(query)) prefix.push(row);
    else if (n.includes(query)) substring.push(row);
  }
  return [...prefix, ...substring];
}

/** Rows for the `/` menu; `query` is the text after `/` up to the caret. */
export function slashMenu(query: string, auth: AuthStatus | null, adapter: AcpCommand[]): MenuSection[] {
  const q = query.toLowerCase();
  const hmuxActions = CLAUDE_ACTIONS.filter((a): a is ClaudeAction & { slash: string } => a.slash !== undefined);
  const owned = new Set(hmuxActions.map((a) => a.slash.toLowerCase()));

  const hmuxRows = rankRows(
    hmuxActions.map((a) => ({
      name: a.slash,
      row: {
        id: `action:${a.id}`,
        label: `/${a.slash}`,
        description: a.description,
        enabled: a.enabled(auth),
        mono: true,
      },
    })),
    q,
  );

  const adapterRows = rankRows(
    adapter
      .filter((c) => !owned.has(c.name.toLowerCase()))
      .map((c) => ({
        name: c.name,
        row: {
          id: `cmd:${c.name}`,
          label: `/${c.name}`,
          description: c.description,
          hint: c.hint ?? undefined,
          enabled: true,
          mono: true,
        },
      })),
    q,
  );

  return [
    { heading: 'hmux', rows: hmuxRows },
    { heading: 'Claude Code', rows: adapterRows },
  ].filter((s) => s.rows.length > 0);
}

/** Disable the action rows while an action is in flight. */
export function lockAccountRows(sections: MenuSection[], locked: boolean): MenuSection[] {
  if (!locked) return sections;
  return sections.map((s) => ({
    ...s,
    rows: s.rows.map((r) => (r.id === 'action:login' || r.id === 'action:logout' || r.id === 'action:reload' ? { ...r, enabled: false } : r)),
  }));
}
