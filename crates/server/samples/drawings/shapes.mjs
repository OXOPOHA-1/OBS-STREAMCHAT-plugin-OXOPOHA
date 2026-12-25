// Pieces of SVG that all the drawings are made of. Every function returns text.

let ids = 0;

export const line = (path, width, color, more = '') =>
  `<path d="${path}" fill="none" stroke="${color}" stroke-width="${width}" stroke-linecap="round" ` +
  `stroke-linejoin="round" ${more}/>`;

export const area = (path, fill, more = '') => `<path d="${path}" fill="${fill}" ${more}/>`;

/** An ellipse, or a circle when there is one radius only. */
export const dot = (x, y, rx, ry, fill, more = '') =>
  `<ellipse cx="${x}" cy="${y}" rx="${rx}" ry="${ry}" fill="${fill}" ${more}/>`;

export const box = (x, y, width, height, radius, fill, more = '') =>
  `<rect x="${x}" y="${y}" width="${width}" height="${height}" rx="${radius}" fill="${fill}" ${more}/>`;

export const group = (transform, body) => `<g transform="${transform}">${body}</g>`;

/** Shows `body` only where the path is. */
export function within(path, body) {
  const id = 'c' + ++ids;
  return `<clipPath id="${id}"><path d="${path}"/></clipPath><g clip-path="url(#${id})">${body}</g>`;
}

/** A gradient from the stops `[place, colour]`: its definition, and the paint that uses it. */
export function fade(stops, { kind = 'linearGradient', at = 'x1="0" y1="0" x2="0" y2="1"' } = {}) {
  const id = 'g' + ++ids;
  const colors = stops.map(([place, color]) => `<stop offset="${place}" stop-color="${color}"/>`).join('');
  return [`<${kind} id="${id}" ${at}>${colors}</${kind}>`, `url(#${id})`];
}

/** A star with four points. */
export const star = (x, y, r, color = '#fff') =>
  area(`M${x} ${y - r}Q${x} ${y} ${x + r} ${y}Q${x} ${y} ${x} ${y + r}Q${x} ${y} ${x - r} ${y}Q${x} ${y} ${x} ${y - r}Z`, color);
