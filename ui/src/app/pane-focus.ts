/** The slice of the API that reports pane focus to the backend. */
interface FocusApi {
  setFocusedAgent(agentId: string | null): Promise<void>;
}

/** Agent whose pane last reported focus to the backend (shared by terminal and chat panes). */
let owner: string | null = null;
/** The last agent whose pane had it, also once that pane is gone. */
let last: string | null = null;

/** Tell the backend this agent's pane is the one being looked at. */
export function claimPaneFocus(api: FocusApi, agentId: string): void {
  owner = agentId;
  last = agentId;
  api.setFocusedAgent(agentId).catch(() => {});
}

/**
 * Clear backend focus, but only if this agent's pane still owns it. A focus
 * left behind makes the backend treat a finished tab as watched: it goes
 * straight to Idle with no Done check and no banner.
 */
export function releasePaneFocus(api: FocusApi, agentId: string): void {
  if (owner !== agentId) return;
  owner = null;
  api.setFocusedAgent(null).catch(() => {});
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
  api.setFocusedAgent(null).catch(() => {});
}

/** Say it again, for a backend that may be new. */
export function repeatPaneFocus(api: FocusApi): void {
  if (owner !== null) api.setFocusedAgent(owner).catch(() => {});
}
