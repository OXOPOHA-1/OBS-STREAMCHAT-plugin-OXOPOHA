// The cat of the sample emotes: what it looks like, and what it does. Every emote stands on a field of
// 128 x 128 and may stick out of it; the finished pictures are cut to what is there.

import { area, box, dot, group, line as stroke, within } from './shapes.mjs';

const C = {
  line: '#33161f', eye: '#2a0f18',
  fur: '#ffab3d', shade: '#ee7f2b', light: '#ffc978', stripe: '#dd6521',
  white: '#fff6e8', whiteShade: '#f3d3b4',
  ear: '#ff93a3', nose: '#e4576f', mouth: '#7a1230', tongue: '#ff6d88', blush: '#ff7f86',
  heart: '#ff3f63', heartShade: '#d81f4f', heartLight: '#ff9db0',
  tear: '#5cc8ff', tearLight: '#e3f7ff', tearLine: '#1f6fb8',
};

const line = (path, width, color = C.line) => stroke(path, width, color);
const flipped = body => group('translate(128 0) scale(-1 1)', body);
const both = body => body + flipped(body);

/** A form with an outline, a crescent of shade at its lower right, and `inside` painted on it. */
function shaped(path, { fill = C.fur, shade = C.shade, dx = -5, dy = -6, inside = '', width = 4.4 } = {}) {
  return within(path, area(path, shade) + area(path, fill, `transform="translate(${dx} ${dy})"`) + inside) +
    line(path, width);
}

/** Arms, legs and tails. */
const limb = (path, width, color = C.fur) => line(path, width + 8.4) + line(path, width, color);

// ---- the cat

const CHIN = 'C113 100 92 116 64 116C36 116 15 100 12 77';
const HEAD = 'M12 77C9 61 13 49 18 41C16.5 31 17 21 19 14.5Q21.5 6 30 10.5C38 14.5 45 21 50 27C59 24.5 69 24.5 78 27' +
  `C83 21 90 14.5 98 10.5Q106.5 6 109 14.5C111 21 111.5 31 110 41C115 49 119 61 116 77${CHIN}Z`;
const HEAD_EARS_DOWN = 'M12 77C10 67 12 58 16 51C8 50 3.5 45 3 38Q3 31.5 10 30C20 27.5 30 27 39 30C54 24 74 24 89 30' +
  `C98 27 108 27.5 118 30Q125 31.5 125 38C124.5 45 120 50 112 51C116 58 118 67 116 77${CHIN}Z`;
const EARS = both(area('M24 44C22.5 33 23.5 24 26 18.5C33 21.5 39 26.5 43 32C35 34.5 28.5 39 24 44Z', C.ear));
const EARS_DOWN = both(area('M10 37C18 34 26 34 33 37C29 41 25 45 22 49C16 47 11 43 10 37Z', C.ear));
const STRIPES = line('M64 22V39', 6.5, C.stripe) + both(
  line('M51 25Q52 31.5 54.5 36', 5.5, C.stripe) + line('M8 74L21 76', 5.5, C.stripe) +
  line('M11 87.5L22 86.5', 5.5, C.stripe));
const MUZZLE = area(
  'M64 58C60 66 55 71 46 75C30 81 27 99 41 109C53 118 75 118 87 109C101 99 98 81 82 75C73 71 68 66 64 58Z', C.white);
const SHINE = area(
  'M20.5 62C21.5 55 24.5 50 28.5 46.5C31 44.5 34 47 32 50C29.5 53.5 27.5 57.5 26.5 63C25.5 67 20 66.5 20.5 62Z', C.light);

const HEAD_UP = shaped(HEAD, { inside: EARS + STRIPES + MUZZLE + SHINE });
const HEAD_SAD = shaped(HEAD_EARS_DOWN, { inside: EARS_DOWN + STRIPES + MUZZLE });
const HAPPY_EYES = both(line('M29 68Q40.5 55 52 68', 5.8));

const nose = (y, scale = 1) => group(`translate(64 ${y}) scale(${scale})`,
  area('M-5.8 -3Q0 -5 5.8 -3Q6.4 .8 0 3.8Q-6.4 .8 -5.8 -3Z', C.nose));

/** An open mouth with a tongue and two teeth. */
const laugh = (path, tongue, tooth) =>
  shaped(path, { fill: C.mouth, shade: C.mouth, width: 4, inside: tongue + both(area(tooth, '#fff')) });

/** A paw seen from the back, fingers up. `side`: -1 the left one, 1 the right one. */
function paw(x, y, scale, angle, side) {
  const form = 'M-14 14C-17 4 -16 -6 -11 -11C-6 -16 6 -16 11 -11C16 -6 17 4 14 14C10 19 -10 19 -14 14Z';
  const fingers = line('M-4.5 -13V-6.5', 3 / scale) + line('M4.5 -13V-6.5', 3 / scale);
  return group(`translate(${x} ${y}) rotate(${angle}) scale(${-side * scale} ${scale})`,
    shaped(form, { fill: C.white, shade: C.whiteShade, dx: -3, dy: -3, width: 4 / scale }) + fingers);
}

// ---- things around it

const drop = (x, y, angle) => group(`translate(${x} ${y}) rotate(${angle}) scale(1.05)`,
  area('M0 -13C5 -5 9 0 9 5.5A9 9 0 0 1 -9 5.5C-9 0 -5 -5 0 -13Z', C.tear,
    `stroke="${C.line}" stroke-width="3.24" stroke-linejoin="round"`) +
  dot(-3, 5, 2.2, 3.4, C.tearLight, 'transform="rotate(20)"'));

function heart(x, y, scale, { width = 4.4, angle = 0, shine = true } = {}) {
  const form = 'M0 30C-12 21 -34 5 -34 -12C-34 -25 -25 -31 -17 -31C-9 -31 -3 -26 0 -19' +
    'C3 -26 9 -31 17 -31C25 -31 34 -25 34 -12C34 5 12 21 0 30Z';
  const light = area('M-26 -11C-26 -19 -21 -23.5 -15.5 -23.5C-19 -20 -21 -16 -21.5 -10Q-24 -7 -26 -11Z', C.heartLight);
  const inside = shine ? light : '';
  return group(`translate(${x} ${y}) rotate(${angle}) scale(${scale})`,
    shaped(form, { fill: C.heart, shade: C.heartShade, dx: -4, dy: -5, width: width / scale, inside }));
}

const zed = (x, y, scale) => group(`translate(${x} ${y}) scale(${scale})`,
  line('M0 0H15L0 17H16', 10 / Math.sqrt(scale)) + line('M0 0H15L0 17H16', 5, '#7fd0ff'));

/** The keyboard, with a few coloured keys. */
function keyboard() {
  const color = (row, i) => {
    if ((i * 7 + row * 5 + 2) % 11 === 0) return '#ff6d88';
    return (i * 5 + row * 3) % 13 === 0 ? '#5cc8ff' : '#e8ebf5';
  };
  let keys = '';
  for (let row = 0; row < 3; row++) {
    for (let i = 0; i < 9; i++) {
      const x = 9 - row * 1.5 + i * (12.2 + row * 0.35);
      keys += box(x, 107.5 + row * 6.3, 9.8 + row * 0.3, 5.4, 1.6, color(row, i));
    }
  }
  const board = 'M10 104L118 104Q122 104 123 108L127 122Q127.5 127 122 127L6 127Q.5 127 1 122L5 108Q6 104 10 104Z';
  return shaped(board, { fill: '#3b3f5c', shade: '#2a2d45', dx: 0, dy: -4, inside: keys });
}

// ---- what it does

/** How many frames those have that move. All others are still. */
export const FRAMES = { murDance: 16, murType: 12 };

/** `time` goes from 0 to 1 and begins anew. */
export const emotes = {
  murLol: () => group('rotate(-9 64 70)',
    HEAD_UP + both(line('M30 55L45.5 63.5L31 71.5', 5.8)) + nose(73) +
    laugh('M39 80Q64 86.5 89 80Q93.5 79.5 93 85C91 102.5 80 111.5 64 111.5C48 111.5 37 102.5 35 85Q34.5 79.5 39 80Z',
      dot(64, 112, 20, 14, C.tongue), 'M43 80L53 82L49.5 91Z')) +
    drop(10, 56, 58) + drop(116, 36, -58),

  murCry: () => {
    const stream = area('M27.5 72C25 88 21 101 24 119Q33.5 125 43.5 118C42.5 103 48 89 52 76Z', C.tear,
      `stroke="${C.tearLine}" stroke-width="2.6" stroke-linejoin="round"`);
    const eye = dot(41, 66, 14, 14.5, C.eye) +
      area('M28.5 71.5Q41 79 53.5 71.5Q51.5 81 41 81Q30.5 81 28.5 71.5Z', '#9be1ff') +
      dot(46, 59.5, 5.8, 5.4, '#fff') + dot(35.5, 65, 2.8, 2.8, '#fff');
    return HEAD_SAD + both(line('M24 53.5Q32 45 43 44', 4.8)) +
      both(stream + line('M35.5 86C33.5 95 32.5 104 33 113', 4.4, C.tearLight)) + both(eye) +
      nose(80, 0.95) + line('M49.5 99Q55 89.5 60 94.5Q64 98.5 68 94.5Q73 89.5 78.5 99', 4.4);
  },

  murWow: () => {
    const eye = dot(39, 62, 18.5, 19.5, '#fff', `stroke="${C.line}" stroke-width="4"`) + dot(41.5, 63, 4.8, 5.4, C.eye);
    const mouth = 'M64 91.5C71.5 91.5 74.5 97 74.5 103.5C74.5 110 71 114.5 64 114.5' +
      'C57 114.5 53.5 110 53.5 103.5C53.5 97 56.5 91.5 64 91.5Z';
    return HEAD_UP + both(eye) + nose(84.5, 0.85) +
      shaped(mouth, { fill: C.mouth, shade: C.mouth, width: 4, inside: dot(64, 114, 8, 6, C.tongue) }) +
      paw(18, 101, 1.06, 14, -1) + paw(110, 101, 1.06, -14, 1);
  },

  murLove: () =>
    group('translate(9 -3) scale(.86)',
      HEAD_UP + HAPPY_EYES + both(dot(25, 80, 7.5, 4.6, C.blush, 'opacity=".75"')) + nose(77)) +
    heart(64, 96, 1.02) + paw(27, 92, 0.84, 32, -1) + paw(101, 92, 0.84, -32, 1) +
    heart(113, 22, 0.36, { width: 3.6, angle: 14, shine: false }),

  murOk: () => {
    const eye = dot(38, 68, 9.5, 12, C.eye) + dot(40.85, 62.96, 3.99, 4.32, '#fff') + dot(34.675, 73.4, 1.9, 2.04, '#fff');
    const hand = 'M88 82C87 78 90 76 94 74.5C99 72.5 101 66 101 60C101 52 113 50.5 115.5 59C117 65 115.5 70 114.5 73.5' +
      'L125 73.5C133 73.5 136 81 131.5 86C136 90 135 97 130 99.5C132 104.5 129 110 124 111C123.5 117.5 118 121.5 112 121.5' +
      'L99 121.5C90 121.5 85 115 85 106Z';
    return group('translate(-6 0) scale(.93)',
      HEAD_UP + eye + line('M25 51Q36 43 48 49', 5) + line('M70 69Q80.5 59 91 69', 5.8) + nose(80, 1.05) +
      line('M43 87Q50 97 62 90Q74 98 86 84', 4.4)) +
      shaped(hand, { fill: C.white, shade: C.whiteShade, dx: -3, dy: -4 }) +
      line('M118.5 86.5H131', 3.4) + line('M118.5 99.5H130', 3.4) + line('M117 111H124', 3.4);
  },

  murSleep: () => {
    const body = 'M24 121C10 88 38 50 84 46C126 43 153 70 152 98C151 114 143 121 130 121Z';
    const stripes = line('M94 40Q97 53 94.5 64', 7, C.stripe) + line('M114 44Q119 56 115.5 67', 7, C.stripe) +
      line('M133 55Q138.5 66 135 76', 7, C.stripe);
    const tail = limb('M147 101C149 117 128 119.5 108 118C96 117 88 117 82 118', 14) +
      line('M97 117.5C91 117.2 86 117.6 82 118', 14, C.white);
    const face = HEAD_UP + both(line('M27.5 69Q39.5 81.5 51.5 69', 6.4)) + nose(81, 1.15) +
      line('M53 89.5Q58.5 96.5 64 89.5Q69.5 96.5 75 89.5', 4.6);
    return shaped(body, { inside: stripes, dy: -7 }) + tail + paw(28, 116, 0.72, -8, -1) + paw(48, 118, 0.72, 4, 1) +
      group('translate(0 29) scale(.74) rotate(-5 64 70)', face) + zed(94, 20, 1.05) + zed(119, 0, 1.4);
  },

  /** From one foot to the other, twice up and down in that time. The tail comes a little late. */
  murDance: time => {
    const turn = time * 2 * Math.PI, sway = Math.sin(turn), beat = Math.cos(2 * turn), late = Math.sin(turn - 1);
    const [hx, hy] = [64 + 9 * sway, 98 - 2 * beat], [nx, ny] = [64 - 4 * sway, 71 + 3 * beat];
    const leg = side => {
      const x = 64 + side * 14.5 + 3 * sway, y = 128 - Math.max(0, side * sway) * 8;
      return limb(`M${hx + side * 11} ${hy + 2}Q${x + side} ${hy + 12} ${x} ${y - 1}`, 13) +
        limb(`M${x - side * 1.5} ${y}H${x + side * 6}`, 9.5, C.white);
    };
    const arm = side => {
      const up = side * sway, x = nx + side * (37 - 5 * up), y = 55 + 13 * up;
      return limb(`M${nx + side * 15} ${ny + 15}Q${nx + side * 34} ${ny + 14} ${x} ${y}`, 11.5) +
        dot(x, y, 9.2, 9.2, C.white, `stroke="${C.line}" stroke-width="4"`);
    };
    const tail = limb(
      `M${hx + 6} ${hy + 6}C${hx + 36} ${hy + 12} ${hx + 40 + 7 * late} ${hy - 8} ${hx + 33 + 13 * late} ${hy - 24}`, 9.5);
    const body = `M${nx - 20} ${ny + 4}C${nx - 23} ${ny + 16} ${hx - 28} ${hy - 6} ${hx - 23} ${hy + 7}` +
      `C${hx - 17} ${hy + 16} ${hx + 17} ${hy + 16} ${hx + 23} ${hy + 7}` +
      `C${hx + 28} ${hy - 6} ${nx + 23} ${ny + 16} ${nx + 20} ${ny + 4}Z`;
    const belly = dot((hx + nx) / 2, (hy + ny) / 2 + 6, 14, 18, C.white);
    const mouth = laugh(
      'M45 81Q64 87 83 81Q87 80.5 86.5 85C85 99 76 106.5 64 106.5C52 106.5 43 99 41.5 85Q41 80.5 45 81Z',
      dot(64, 106, 15, 11, C.tongue), 'M47.5 80L56 82.5L53 90.5Z');
    return tail + arm(-1) + arm(1) + leg(-1) + leg(1) + shaped(body, { inside: belly }) +
      group(`translate(${nx} ${ny - 26}) rotate(${-10 * sway}) scale(.7) translate(-64 -71)`,
        HEAD_UP + HAPPY_EYES + nose(76, 1.1) + mouth);
  },

  /** Both paws in turn, each on three different keys. */
  murType: time => {
    const frame = Math.floor(time * FRAMES.murType + 0.001), left = Math.floor(frame / 2) % 2 === 0, between = frame % 2;
    const [leftKey, rightKey] = [[34, 98], [46, 88], [38, 94]][Math.floor(frame / 4)];
    const hand = side => {
      const x = side < 0 ? leftKey : rightKey + 4, lifted = left === side < 0;
      const y = lifted ? 86 + between * 5 : 107 - between * 3;
      return limb(`M${64 + side * 26} 101C${64 + side * 42} ${lifted ? 104 : 90} ${x + side * 16} ${y - 2} ${x} ${y - 2}`, 12.5) +
        paw(x, y, 0.8, 180 + side * 10, side);
    };
    const eye = dot(40, 66, 10.5, 11, C.eye) + dot(43, 61.5, 3.8, 3.4, '#fff') +
      area('M27 60Q40 50 54 62L54 50L27 48Z', C.fur) + line('M27.5 56Q40 54.5 53 63', 5);
    const nod = frame % 4 < 2 ? 0 : 1.2;
    return shaped('M26 128C24 108 34 92 64 92C94 92 104 108 102 128Z') +
      group(`translate(12 ${nod}) scale(.81)`, HEAD_UP + both(eye) + nose(78) + line('M54 89Q59 85 64 88Q69 85 74 89', 4.2)) +
      keyboard() + hand(-1) + hand(1);
  },
};
