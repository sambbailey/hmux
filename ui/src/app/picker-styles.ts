/**
 * Styles shared by the footer pickers (model, effort), so both look and
 * behave from one definition. Look: `.hmx-pill` / `.hmx-pop` (styles.css),
 * shared with the usage meter.
 */
export const PICKER_STYLES = `
  :host { position: relative; display: flex; flex: none; align-items: center; }
  .name { color: var(--text); }
  .chev { flex: none; color: var(--text-3); }

  .panel {
    position: fixed; width: 272px; max-height: 60vh; display: flex; flex-direction: column; overflow: hidden;
  }
  .busy { flex: none; padding: 10px 14px; border-bottom: 1px solid var(--hairline); }
  .list { flex: 1; min-height: 0; overflow-y: auto; padding: 4px; outline: 0; }
  .row {
    display: flex; align-items: center; gap: 6px; width: 100%; min-height: 30px; padding: 0 10px; box-sizing: border-box;
    border: 0; border-radius: 6px; background: transparent; text-align: left;
    font: inherit; font-size: calc(12.5px * var(--text-scale, 1)); color: var(--text); cursor: default;
  }
  .row.active:not(:disabled) { background: var(--row-active); }
  .row:disabled { color: var(--text-3); }
  .label { font-weight: 500; }
  .check { margin-left: auto; padding-left: 12px; color: var(--text-2); font-size: calc(11px * var(--text-scale, 1)); }
`;
