// hmux QA driver helper. Evaluated in the main webview by the QA build only
// (src-tauri/src/qa_driver.rs); never part of prod or dev builds. Every
// function returns plain JSON-serialisable data and never throws.
(function () {
  function all(selector) {
    try {
      return { list: Array.from(document.querySelectorAll(selector)) };
    } catch (_) {
      return { error: 'bad_selector' };
    }
  }

  function click(selector, index) {
    var r = all(selector);
    if (r.error) return r;
    var el = r.list[index == null ? 0 : index];
    if (!el) return { error: 'not_found' };
    el.click();
    return { clicked: true };
  }

  function text(selector) {
    var r = all(selector);
    if (r.error) return r;
    return r.list.map(function (el) {
      return {
        text: (el.textContent || '').trim(),
        title: el.getAttribute('title'),
        ariaLabel: el.getAttribute('aria-label'),
        ariaSelected: el.getAttribute('aria-selected'),
        ariaExpanded: el.getAttribute('aria-expanded'),
        className: typeof el.className === 'string' ? el.className : String(el.getAttribute('class') || ''),
        disabled: !!el.disabled,
      };
    });
  }

  // The physical key a US keyboard sends for `key`: the app matches its
  // shortcuts on `code`, so an event without one triggers none of them.
  var PUNCTUATION = {
    ',': 'Comma', '.': 'Period', '/': 'Slash', ';': 'Semicolon', "'": 'Quote', '[': 'BracketLeft', ']': 'BracketRight',
    '\\': 'Backslash', '-': 'Minus', '=': 'Equal', '`': 'Backquote', ' ': 'Space',
  };

  function codeFor(key) {
    if (/^[a-zA-Z]$/.test(key)) return 'Key' + key.toUpperCase();
    if (/^[0-9]$/.test(key)) return 'Digit' + key;
    // Named keys (Enter, Escape, ArrowLeft, Tab, …) have the same code.
    return PUNCTUATION[key] || key;
  }

  function key(opts) {
    var target;
    if (opts.selector) {
      var r = all(opts.selector);
      if (r.error) return r;
      target = r.list[0];
      if (!target) return { error: 'not_found' };
    } else {
      target = document.activeElement || document.body;
    }
    var init = {
      key: opts.key,
      code: codeFor(String(opts.key)),
      ctrlKey: !!opts.ctrl,
      altKey: !!opts.alt,
      shiftKey: !!opts.shift,
      metaKey: !!opts.meta,
      bubbles: true,
      cancelable: true,
    };
    target.dispatchEvent(new KeyboardEvent('keydown', init));
    target.dispatchEvent(new KeyboardEvent('keyup', init));
    return { dispatched: true };
  }

  window.__hmuxQa = { click: click, text: text, key: key };
})();
