// Colours as the eye sees them: contrast, lighter and darker, and "the same colour, but one that can be read
// here". Used by the theme (js/theme.js) and by the own chat in the style of the stream (js/dock-style.js).
//
// A colour is [red, green, blue, seen], 0 to 255 and 0 to 1.
(function () {
  'use strict';

  const WHITE = [255, 255, 255, 1];
  const BLACK = [0, 0, 0, 1];

  // #rgb, #rrggbb, #rrggbbaa; anything else is nothing.
  function parse(v) {
    const m = /^#([0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{8})$/i.exec(String(v || '').trim());
    if (!m) return null;
    const hex = m[1].length === 3 ? m[1].replace(/./g, '$&$&') : m[1];
    const at = i => parseInt(hex.slice(i, i + 2), 16);
    return [at(0), at(2), at(4), hex.length === 8 ? at(6) / 255 : 1];
  }
  const byte = v => Math.round(Math.min(255, Math.max(0, v)));
  const hex = c => '#' + c.slice(0, 3).map(v => byte(v).toString(16).padStart(2, '0')).join('');
  const css = c => (c[3] >= 1 ? hex(c) : 'rgba(' + c.slice(0, 3).map(byte).join(', ') + ', ' + Math.round(c[3] * 1000) / 1000 + ')');
  const seen = (c, part) => [c[0], c[1], c[2], c[3] * part];
  // What is seen of `top` lying on `under`, which hides everything behind it.
  const over = (top, under) => [0, 1, 2].map(i => top[i] * top[3] + under[i] * (1 - top[3])).concat(1);
  const mix = (a, b, part) => a.map((v, i) => v + (b[i] - v) * part);

  const linear = v => { v /= 255; return v <= 0.04045 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4); };
  const onScreen = v => 255 * (v <= 0.0031308 ? v * 12.92 : 1.055 * Math.pow(v, 1 / 2.4) - 0.055);
  const luminance = c => 0.2126 * linear(c[0]) + 0.7152 * linear(c[1]) + 0.0722 * linear(c[2]);
  // How well one can be read on the other, 1 to 21 (WCAG).
  function ratio(a, b) {
    const x = luminance(a), y = luminance(b);
    return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
  }

  // Oklab: brightness as the eye sees it, then two directions of colour.
  function toLab(c) {
    const r = linear(c[0]), g = linear(c[1]), b = linear(c[2]);
    const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
    const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
    const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
    return [0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
      1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
      0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s];
  }
  function toLinear(lab) {
    const l = Math.pow(lab[0] + 0.3963377774 * lab[1] + 0.2158037573 * lab[2], 3);
    const m = Math.pow(lab[0] - 0.1055613458 * lab[1] - 0.0638541728 * lab[2], 3);
    const s = Math.pow(lab[0] - 0.0894841775 * lab[1] - 1.291485548 * lab[2], 3);
    return [4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
      -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
      -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s];
  }
  // Not every strength of a colour exists on a screen at every brightness: as strong as it can be.
  function fromLab(lab) {
    const bright = Math.min(1, Math.max(0, lab[0]));
    for (let strong = 1; ; strong = Math.max(0, strong - 0.04)) {
      const out = toLinear([bright, lab[1] * strong, lab[2] * strong]);
      if (strong === 0 || out.every(v => v > -0.0005 && v < 1.0005)) return out.map(v => onScreen(Math.min(1, Math.max(0, v)))).concat(1);
    }
  }
  // As much brighter (below 0: darker) as `by` says, of the way from black to white.
  function step(c, by) {
    const lab = toLab(c);
    return fromLab([lab[0] + by, lab[1], lab[2]]);
  }
  // By so many percent of the way to white or, below 0, to black.
  function toned(c, percent) {
    const part = Math.min(100, Math.abs(percent)) / 100, lab = toLab(c);
    return fromLab([lab[0] + ((percent > 0 ? 1 : 0) - lab[0]) * part, lab[1] * (1 - part), lab[2] * (1 - part)]).slice(0, 3).concat(c[3]);
  }

  const least = (c, grounds) => Math.min.apply(null, grounds.map(g => ratio(c, g)));
  // The colour itself if it can be read on all these grounds, otherwise the nearest tone of it that can: lighter or
  // darker, whichever is the smaller change. When no tone is enough, the best there is.
  // `enough` is one number, or a list with one for each ground.
  function legible(c, grounds, enough = 4.5) {
    const reads = letter => grounds.every((g, i) => ratio(letter, g) >= (Array.isArray(enough) ? enough[i] : enough));
    if (reads(c)) return c;
    for (let percent = 2; percent <= 100; percent += 2) {
      for (const way of [percent, -percent]) {
        const out = toned(c, way);
        if (reads(out)) return out;
      }
    }
    return least(WHITE, grounds) >= least(BLACK, grounds) ? WHITE : BLACK;
  }

  window.Colors = { WHITE, BLACK, parse, hex, css, seen, over, mix, luminance, ratio, least, toLab, fromLab, step, toned, legible };
})();
