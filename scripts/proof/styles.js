// The style values a screen uses and the theme tokens it offers, evaluated in
// the page. Colours come back as "rgb(r, g, b)" or "rgba(r, g, b, a)" so that
// color-mix, oklch and hex compare.
(() => {
  const canvas = document.createElement('canvas');
  canvas.width = canvas.height = 1;
  const paint = canvas.getContext('2d', { willReadFrequently: true });

  const colour = (value) => {
    if (!CSS.supports('color', value)) return null;
    paint.clearRect(0, 0, 1, 1);
    paint.fillStyle = value;
    paint.fillRect(0, 0, 1, 1);
    const [r, g, b, a] = paint.getImageData(0, 0, 1, 1).data;
    if (a === 0) return 'transparent';
    return a === 255 ? `rgb(${r}, ${g}, ${b})` : `rgba(${r}, ${g}, ${b}, ${Math.round((a / 255) * 100) / 100})`;
  };
  const family = (value) => value.split(',')[0].trim().replace(/^["']|["']$/g, '');

  const root = document.documentElement;
  const name = (el) => {
    const classes = [...el.classList].filter((c) => !c.startsWith('ng-') && !c.includes('_ng')).sort();
    return [el.tagName.toLowerCase(), ...classes].join('.');
  };
  const selector = (el) => {
    const parts = [];
    for (let e = el; e && e !== document.body && parts.length < 4; e = e.parentElement) parts.unshift(name(e));
    return parts.join(' > ') || name(el);
  };
  const visible = (el) => {
    const r = el.getBoundingClientRect();
    if (r.width <= 1 || r.height <= 1) return false;
    if (getComputedStyle(el).visibility !== 'visible') return false;
    let opacity = 1;
    for (let e = el; e && opacity > 0.05; e = e.parentElement) opacity *= Number(getComputedStyle(e).opacity);
    return opacity > 0.05;
  };

  const used = new Map();
  const use = (prop, value, el) => {
    if (!value || value === 'transparent') return;
    const key = `${prop} ${value}`;
    if (!used.has(key)) used.set(key, { prop, value, selector: selector(el) });
  };
  for (const el of [document.body, ...document.body.querySelectorAll('*')]) {
    if (el.closest('svg') && el.tagName.toLowerCase() !== 'svg') continue;
    if (!visible(el)) continue;
    const s = getComputedStyle(el);
    // `style="--tint: #7aa2f7"`: a colour the page picks from the item's data (a
    // tint per workspace), so what CSS mixes from it can't be compared between runs.
    const picks = [...el.style].some((p) => {
      const v = el.style.getPropertyValue(p).trim();
      return p.startsWith('--') && (v.startsWith('var(--') || CSS.supports('color', v));
    });
    if (!picks) {
      use('color', colour(s.color), el);
      use('background-color', colour(s.backgroundColor), el);
      for (const side of ['Top', 'Right', 'Bottom', 'Left']) {
        if (parseFloat(s[`border${side}Width`]) > 0) use('border-color', colour(s[`border${side}Color`]), el);
      }
    }
    use('font-family', family(s.fontFamily), el);
    use('font-size', s.fontSize, el);
    if (s.borderRadius !== '0px') use('border-radius', s.borderRadius, el);
  }

  // Every custom property :root declares, whatever it holds.
  const declared = new Set();
  const walk = (rules) => {
    for (const rule of rules) {
      if (rule.style) for (const p of rule.style) p.startsWith('--') && declared.add(p);
      if (rule.cssRules) walk(rule.cssRules);
    }
  };
  for (const sheet of document.styleSheets) {
    try {
      walk(sheet.cssRules);
    } catch {
      // A stylesheet from elsewhere can't be read.
    }
  }
  for (const p of root.style) p.startsWith('--') && declared.add(p);

  const tokens = new Set();
  const probe = document.createElement('span');
  root.appendChild(probe);
  const computed = getComputedStyle(root);
  for (const prop of declared) {
    const value = computed.getPropertyValue(prop).trim();
    if (!value) continue;
    if (CSS.supports('color', value)) {
      // Resolves var() and currentColor before painting.
      probe.style.color = value;
      tokens.add(colour(getComputedStyle(probe).color));
    } else if (CSS.supports('width', value)) {
      probe.style.cssText = `position:absolute;display:block;width:${value}`;
      tokens.add(getComputedStyle(probe).width);
      probe.style.cssText = '';
    } else if (CSS.supports('font-family', value)) {
      tokens.add(family(value));
    }
  }
  probe.remove();
  tokens.delete('transparent');
  tokens.delete(null);

  return { used: [...used.values()], tokens: [...tokens] };
})();
