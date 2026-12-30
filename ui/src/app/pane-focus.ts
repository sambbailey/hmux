/** The slice of the API that reports pane focus to the backend. */
interface FocusApi {
  setFocusedAgent(agentId: string | null): Promise<void>;
}

/** Agent whose pane last reported focus to the backend (shared by terminal and chat panes). */
let owner: string | null = null;
/** The last agent whose pane had it, also once that pane is gone. */
let last: string | null = null;
/** The agent shown over the panes (Overview's panel, a ticket's planning chat), which has the focus instead of `owner` for as long as it is open. */
let borrower: string | null = null;

/** Tell the backend this agent's pane is the one being looked at. */
export function claimPaneFocus(api: FocusApi, agentId: string): void {
  owner = agentId;
  last = agentId;
  if (borrower === null) api.setFocusedAgent(agentId).catch(() => {});
}

/**
 * Clear backend focus, but only if this agent's pane still owns it. A focus
 * left behind makes the backend treat a finished tab as watched: it goes
 * straight to Idle with no Done check and no banner.
 */
export function releasePaneFocus(api: FocusApi, agentId: string): void {
  if (owner !== agentId) return;
  owner = null;
  if (borrower === null) api.setFocusedAgent(null).catch(() => {});
}

/**
 * True when `agentId`'s new pane replaces its old one (an agent put a simulator
 * beside it, say) rather than showing another tab: nobody asked for the
 * keyboard. Ask before `claimPaneFocus`.
 */
export function isRemount(agentId: string): boolean {
  return last === agentId;
}

/** The keyboard is in a field outside the panes (⌘K, the commit message), or anywhere in a dialog: Enter and Esc are for its buttons. */
export function typingOutsidePanes(): boolean {
  const at = document.activeElement;
  return !!at?.matches('input, textarea, [contenteditable], [aria-modal="true"], [aria-modal="true"] *') && !at.closest('hmx-agent-cell, hmx-sim-pane');
}

/** No agent's pane has focus: something else does. */
export function clearPaneFocus(api: FocusApi): void {
  owner = null;
  last = null;
  if (borrower === null) api.setFocusedAgent(null).catch(() => {});
}

/** Say it again, for a backend that may be new. */
export function repeatPaneFocus(api: FocusApi): void {
  const id = borrower ?? owner;
  if (id !== null) api.setFocusedAgent(id).catch(() => {});
}

/**
 * Give the agent shown over the panes the focus. Resolves once the backend knows; call the
 * result to give it back to the pane underneath, if one is still there.
 *
 * Uncovering the tabs marks whichever agent has the focus as seen, so claim
 * it before saying they are uncovered, and cover them before giving it back.
 */
export async function borrowPaneFocus(api: FocusApi, agentId: string): Promise<() => Promise<void>> {
  const had = borrower ?? owner;
  borrower = agentId;
  // Each machine keeps its own focus: this one's would stay on the old agent when the new one is on a remote.
  if (had !== null) await api.setFocusedAgent(null).catch(() => {});
  await api.setFocusedAgent(agentId).catch(() => {});
  return async () => {
    if (borrower !== agentId) return;
    borrower = null;
    await api.setFocusedAgent(owner).catch(() => {});
  };
}
