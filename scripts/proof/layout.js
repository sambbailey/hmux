// The Proof layout rules, evaluated in the page. Returns
// { rule, selector, text, box: {x,y,w,h} }[] with boxes in page coordinates.
(() => {
  const TOLERANCE = 1;
  const CONTROL =
    'button, a[href], input, select, textarea, [role=button], [role=tab], [role=menuitem], [role=checkbox], [role=switch], [tabindex="0"]';
  // Things that are meant to sit over the page.
  const POPUP =
    '[role=menu], [role=listbox], [role=dialog], [role=alertdialog], [role=tooltip], [popover], dialog, .hmx-pop, .cdk-overlay-container';

  const found = [];
  const root = document.documentElement;
  const css = (el) => getComputedStyle(el);
  const rect = (el) => el.getBoundingClientRect();

  const visible = (el) => {
    const r = rect(el);
    // A 1 px box is a screen-reader-only element.
    if (r.width <= 1 || r.height <= 1) return false;
    if (css(el).visibility !== 'visible') return false;
    let opacity = 1;
    for (let e = el; e && opacity > 0.05; e = e.parentElement) opacity *= Number(css(e).opacity);
    return opacity > 0.05;
  };

  const name = (el) => {
    const classes = [...el.classList].filter((c) => !c.startsWith('ng-') && !c.includes('_ng')).sort();
    return [el.tagName.toLowerCase(), ...classes].join('.');
  };
  const selector = (el) => {
    const parts = [];
    for (let e = el; e && e !== document.body && parts.length < 4; e = e.parentElement) parts.unshift(name(e));
    return parts.join(' > ') || name(el);
  };

  const add = (rule, el, box = rect(el)) =>
    found.push({
      rule,
      selector: selector(el),
      text: (el.innerText || el.getAttribute('aria-label') || el.value || '').trim().slice(0, 80),
      box: {
        x: Math.round(box.left + scrollX),
        y: Math.round(box.top + scrollY),
        w: Math.round(box.width),
        h: Math.round(box.height),
      },
    });

  const scrolls = (v) => v === 'auto' || v === 'scroll';
  const clips = (el) => css(el).overflowX !== 'visible' || css(el).overflowY !== 'visible';
  const ellipsis = (el) => css(el).textOverflow === 'ellipsis' || css(el).webkitLineClamp !== 'none';

  /** The ancestor whose overflow applies to `el`. */
  const clipper = (el) => {
    const position = css(el).position;
    if (position === 'fixed') return null;
    for (let a = el.parentElement; a && a !== document.body && a !== root; a = a.parentElement) {
      if (!clips(a)) continue;
      // An absolute box escapes ancestors that do not hold its containing block.
      if (position === 'absolute' && el.offsetParent && !a.contains(el.offsetParent)) continue;
      return a;
    }
    return null;
  };

  const all = [...document.body.querySelectorAll('*')].filter(
    (el) => !el.closest('svg') || el.tagName.toLowerCase() === 'svg',
  );
  const shown = all.filter(visible);

  // sideways
  const sideways = root.scrollWidth > root.clientWidth + TOLERANCE;
  if (sideways) {
    add('sideways', root, { left: -scrollX, top: -scrollY, width: root.scrollWidth, height: root.clientHeight });
  }

  // overflow
  const overflowing = [];
  for (const el of shown) {
    if (overflowing.some((o) => o.contains(el))) continue;
    const r = rect(el);
    const a = clipper(el);
    let out = false;
    if (a) {
      if (ellipsis(a)) continue;
      const box = rect(a);
      const s = css(a);
      const left = box.left + parseFloat(s.borderLeftWidth);
      const right = box.right - parseFloat(s.borderRightWidth);
      const top = box.top + parseFloat(s.borderTopWidth);
      const bottom = box.bottom - parseFloat(s.borderBottomWidth);
      if (!scrolls(s.overflowX)) out ||= r.left < left - TOLERANCE || r.right > right + TOLERANCE;
      if (!scrolls(s.overflowY)) out ||= r.top < top - TOLERANCE || r.bottom > bottom + TOLERANCE;
    } else if (!sideways) {
      out = r.right > root.clientWidth + TOLERANCE || r.left < -TOLERANCE;
    }
    if (out) {
      overflowing.push(el);
      add('overflow', el);
    }
  }

  // overlap
  /** The part of `r` that the ancestors of `el` let through. */
  const clipped = (el, r) => {
    let { left, top, right, bottom } = r;
    for (let a = el.parentElement; a && a !== document.body; a = a.parentElement) {
      if (!clips(a)) continue;
      const box = rect(a);
      left = Math.max(left, box.left);
      top = Math.max(top, box.top);
      right = Math.min(right, box.right);
      bottom = Math.min(bottom, box.bottom);
    }
    return { left, top, right, bottom };
  };
  const layer = (el) => {
    for (let e = el; e && e !== document.body; e = e.parentElement) {
      if (['fixed', 'absolute', 'sticky'].includes(css(e).position)) return e;
    }
    return null;
  };
  const textNodes = (el) => [...el.childNodes].filter((n) => n.nodeType === 3 && n.textContent.trim());
  const controls = shown.filter((el) => el.matches(CONTROL));
  const items = [
    ...controls.map((el) => ({ el, control: true, rects: [clipped(el, rect(el))] })),
    ...shown
      .filter((el) => !el.matches(CONTROL) && textNodes(el).length)
      .map((el) => ({
        el,
        control: false,
        rects: textNodes(el).flatMap((n) => {
          const range = document.createRange();
          range.selectNodeContents(n);
          return [...range.getClientRects()].map((r) => clipped(el, r));
        }),
      })),
  ];
  const meet = (a, b) =>
    Math.min(a.right, b.right) - Math.max(a.left, b.left) > 2 &&
    Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 2;
  const labels = (control, el) => [...(control.labels ?? [])].some((l) => l === el || l.contains(el));
  items.forEach((a, i) => {
    for (const b of items.slice(i + 1)) {
      if (!a.control && !b.control) continue;
      if (a.el.contains(b.el) || b.el.contains(a.el)) continue;
      if (labels(a.el, b.el) || labels(b.el, a.el)) continue;
      const la = layer(a.el);
      const lb = layer(b.el);
      if ((la && !la.contains(b.el)) || (lb && !lb.contains(a.el))) continue;
      if (a.rects.some((x) => b.rects.some((y) => meet(x, y)))) add('overlap', a.el);
    }
  });

  // covered
  const modal = [...document.querySelectorAll('[aria-modal=true], dialog[open], [role=dialog]')].filter(visible);
  const scrolled = [root, ...all.filter((el) => el.scrollTop || el.scrollLeft || el.scrollHeight > el.clientHeight || el.scrollWidth > el.clientWidth)].map(
    (el) => [el, el.scrollLeft, el.scrollTop],
  );
  for (const el of controls) {
    if (css(el).pointerEvents === 'none') continue;
    if (modal.length && !modal.some((m) => m.contains(el))) continue;
    el.scrollIntoView({ block: 'center', inline: 'center' });
    const r = rect(el);
    const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    if (hit && (el === hit || el.contains(hit) || labels(el, hit))) continue;
    if (hit?.closest(POPUP) && !hit.closest(POPUP).contains(el)) continue;
    add('covered', el);
  }
  for (const [el, left, top] of scrolled) {
    el.scrollLeft = left;
    el.scrollTop = top;
  }

  // small
  const big = (el) => el && rect(el).width >= 20 && rect(el).height >= 20;
  for (const el of controls) {
    if (big(el)) continue;
    if ([...(el.labels ?? [])].some(big) || big(el.closest('label'))) continue;
    if (big(el.parentElement?.closest(CONTROL))) continue;
    add('small', el);
  }

  // cut
  for (const el of shown) {
    if (!textNodes(el).length || el.matches('input, textarea, select')) continue;
    const s = css(el);
    if (!['hidden', 'clip'].includes(s.overflowX) || ellipsis(el)) continue;
    if (el.clientWidth && el.scrollWidth > el.clientWidth + TOLERANCE) add('cut', el);
  }

  return found;
})();
