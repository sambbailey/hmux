/**
 * Terminals and simulators take keys through a hidden textarea. macOS treats
 * it as a text field and pops up "Write with Siri" / Writing Tools, autocorrect
 * and spellcheck over the pane. Opt it out of all of them.
 */
export function quietTextInput(ta: HTMLTextAreaElement): void {
  ta.setAttribute('writingsuggestions', 'false');
  ta.setAttribute('autocorrect', 'off');
  ta.setAttribute('autocapitalize', 'off');
  ta.setAttribute('autocomplete', 'off');
  ta.spellcheck = false;
}
