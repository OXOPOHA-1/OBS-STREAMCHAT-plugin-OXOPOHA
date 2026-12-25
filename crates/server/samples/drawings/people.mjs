// The pictures of the people in the samples, one per name. 160 x 160, without transparency: the chat cuts
// circles or rounded squares out of them, so nothing important is in the corners.

import { area, box, dot, fade, group, line as stroke, star, within } from './shapes.mjs';

const line = (path, width, color) => stroke(path, width, color);
const circle = (x, y, r, fill, more) => dot(x, y, r, r, fill, more);
const both = body => body + group('translate(160 0) scale(-1 1)', body);
const ground = fill => area('M0 0H160V160H0Z', fill);

export const people = {
  /** A guard dog: dark glasses, a suit and a wire at the ear. */
  oxopoha() {
    const head = 'M33 80C30 48 52 34 80 34C108 34 130 48 127 80C131 104 116 124 80 124C44 124 29 104 33 80Z';
    const muzzle = 'M80 80C64 76 45 84 43 101C41 117 57 123 68 119C75 116 79 111 80 107' +
      'C81 111 85 116 92 119C103 123 119 117 117 101C115 84 96 76 80 80Z';
    const glasses = 'M35 54L125 54L122 59L118.5 72Q116 80 106 80H98Q88 80 85.5 70' +
      'L84.5 65H75.5L74.5 70Q72 80 62 80H54Q44 80 41.5 72L38 59Z';
    const suit = area('M10 160C12 134 38 125 58 122H102C122 125 148 134 150 160Z', '#262a42') +
      area('M58 120L80 152L102 120Z', '#fff') + area('M75 130H85L88.5 137L84.5 160H75.5L71.5 137Z', '#e5414f') +
      both(area('M58 120L44 128L52 142L46 146L66 160H78Z', '#363b5c'));
    const ears = both(area('M40 56C24 50 17 36 25 26C40 23 54 31 60 42C56 53 49 59 40 56Z', '#9c5c34') +
      area('M39 50C30 46 26 38 29 32C38 32 47 37 51 44C48 50 44 52 39 50Z', '#c77f63'));
    const fur = within(head, area(head, '#c4824d') + area(head, '#d3925b', 'transform="translate(-7 -6)"') +
      area('M80 30C91 32 91 52 88 74H72C69 52 69 32 80 30Z', '#fff1e2'));
    const tooth = area('M64 117.5L67 107.5L71.5 116Z', '#fff', 'stroke="#d9b99a" stroke-width="1.5" stroke-linejoin="round"');
    const freckles = both(circle(57, 102, 1.8, '#d9b99a') + circle(51, 108, 1.8, '#d9b99a') + circle(60, 110, 1.8, '#d9b99a'));
    const nose = area('M67 80Q80 73 93 80Q94 91 80 93.5Q66 91 67 80Z', '#1d1a26') +
      area('M72 80.5Q79 77.5 85 79.5Q82 82.5 73.5 83Z', '#565066');
    const shine = area('M50 58H60L51 76Q46 74 45 69Z', '#fff', 'opacity=".22"') +
      area('M97 58H107L98 76Q93 74 92 69Z', '#fff', 'opacity=".22"');
    let wire = '';
    for (let i = 0; i < 10; i++) {
      const x = 128.5 - i * i * 0.1, y = 76 + i * 5.2;
      wire += dot(x, y, 4.4, 2.7, 'none', `stroke="#f7f8fc" stroke-width="1.9" transform="rotate(-18 ${x} ${y})"`);
    }
    return ground('#ffc42e') + area('M0 0H160L0 160Z', '#ffd152') + suit + ears + fur +
      area('M58 108C58 130 102 130 102 108Z', '#efd2b6') + area(muzzle, '#fff1e2') + both(tooth) +
      line('M80 92V106', 3, '#b98d70') + freckles + nose + area(glasses, '#14131c') + shine +
      wire + dot(125, 69, 4.6, 5.4, '#f7f8fc') + dot(124, 68, 1.8, 2.2, '#b9c0d6');
  },

  /** A guy with a headset. */
  macksos() {
    const face = 'M50 64C50 40 110 40 110 64V86C110 108 95 119 80 119C65 119 50 108 50 86Z';
    const wall = '#5bdccb', hair = '#33254d', yellow = '#ffb521', dark = '#23263c';
    const pattern = line('M27 36V52M19 44H35M134 30V46M126 38H142', 5, wall) +
      line('M8 92L16 84L24 92L32 84M124 100L132 92L140 100L148 92', 5, wall) +
      circle(50, 12, 4.5, wall) + circle(112, 10, 4.5, wall) + circle(14, 66, 4.5, wall) + circle(146, 70, 4.5, wall);
    const hoodie = area('M14 160C16 138 40 128 62 124H98C120 128 144 138 146 160Z', '#2a2f4a') +
      area('M56 124C54 144 106 144 104 124L98 118H62Z', '#1c2036') +
      area('M68 106H92V126C92 136 68 136 68 126Z', '#d98f69') + line('M66 137V150M94 137V146', 3.4, '#f4f6ff');
    const skin = within(face, area(face, '#f8c19b') +
      area('M88 30H120V124H84C92 104 92 60 88 30Z', '#e9a47c', 'opacity=".55"'));
    const curls = 'M43 74C36 40 54 22 84 20C112 19 124 42 117 73C115 65 112 60 106 57' +
      'C101 60 93 59 87 53C80 61 66 63 58 60C51 63 46 67 43 74Z';
    const top = area(curls, hair) + area('M56 40C64 31 76 28 88 29C76 33 66 39 61 49Q55 47 56 40Z', '#55407c');
    const headset = line('M39 82C34 36 54 15 80 15C106 15 126 36 121 82', 8, yellow) +
      line('M47 48C53 30 65 22 80 22', 3, '#ffd77a') +
      both(box(28, 68, 20, 36, 9, yellow) + box(42, 72, 9, 28, 4.5, dark)) + box(32, 74, 5, 22, 2.5, '#ffd77a') +
      line('M40 102C42 118 54 122 66 114', 3.6, dark) + box(62, 108, 13, 8, 4, dark, 'transform="rotate(-18 68 112)"');
    const looks = both(line('M60 73.5Q66 70 72 72.5', 3.6, hair) + dot(67, 82.5, 3.8, 4.8, hair)) +
      line('M80 86L77.5 94H81.5', 2.8, '#d98a63') + line('M80 105Q89 106 94 99.5', 3.4, '#8f3f3a');
    return ground('#1fbfab') + pattern + hoodie + skin + top + headset + looks;
  },

  /** A hand of ice, a snowflake on the tip of its finger. */
  ice_finger() {
    const [skyDef, sky] = fade([[0, '#2f6fe6'], [1, '#0d2a7a']], { kind: 'radialGradient', at: 'cx=".4" cy=".25" r=".95"' });
    const [iceDef, ice] = fade([[0, '#dcf7ff'], [0.5, '#8fdcff'], [1, '#49a8f0']]);
    const edge = 'stroke="#1f66bd" stroke-width="3.6" stroke-linejoin="round"';
    const finger = (x, y, width, height) =>
      box(x, y, width, height, width / 2, ice, edge) + line(`M${x + 6} ${y + 9}V${y + 17}`, 3.4, '#fff');
    const thumb = 'M57 111Q75 103 101 115';
    const hand = area('M54 88V124C54 142 68 152 88 152C112 152 128 140 128 120V92Z', ice, edge) +
      finger(109, 78, 19.5, 38) + finger(91.5, 72, 20, 43) + finger(73.5, 69, 20.5, 46) +
      box(51, 47, 25, 70, 12.5, ice, edge) + line('M59 60V84', 4, '#fff') +
      line(thumb, 26, '#1f66bd') + line(thumb, 18.8, '#a8e6ff') + line('M59 106Q75 100 91 105', 3.6, '#fff') +
      line('M92 141Q110 139 117 126', 3.6, '#d5f3ff');
    const arm = 'M0 -20V20M0 -12L-6 -18M0 -12L6 -18M0 12L-6 18M0 12L6 18';
    const flake = [0, 60, 120].map(angle => group(`translate(61 28) rotate(${angle}) scale(.95)`, line(arm, 4 / 0.95, '#fff')));
    const snow = [[98, 26], [142, 74], [28, 118]].map(([x, y]) => circle(x, y, 2.6, '#d5f1ff'));
    return skyDef + iceDef + ground(sky) +
      circle(62, 30, 40, '#6fb2ff', 'opacity=".22"') + circle(62, 30, 29, '#9fd4ff', 'opacity=".25"') +
      group('rotate(-5 84 100)', hand) + flake.join('') + star(124, 44, 11) + star(26, 74, 7, '#d5f1ff') +
      snow.join('') + circle(108, 58, 2, '#fff');
  },

  /** A cactus that is not impressed. */
  kaktoos() {
    const body = 'M56 56C56 22 104 22 104 56V126H56Z';
    const ink = '#173a27', light = '#63cc8d';
    const arms = line('M60 98H42Q36 98 36 92V76', 19, '#39a866') + line('M100 88H118Q124 88 124 82V62', 19, '#39a866') +
      line('M32.5 78V90M120.5 64V78', 3, light);
    const trunk = within(body, area(body, '#2d9156') + area(body, '#3fb670', 'transform="translate(-8 0)"') +
      line('M64 40V130', 3, light) + stroke('M80 86V130', 3, '#2d9156', 'opacity=".5"') +
      stroke('M95 44V130', 3, '#2d9156', 'opacity=".6"'));
    const spines = [[36, 72], [124, 60], [72, 100], [89, 106], [66, 112], [97, 92]]
      .map(([x, y]) => line(`M${x - 3} ${y - 3}L${x} ${y}L${x + 3} ${y - 3}`, 2, '#d8f7c8')).join('');
    const eyes = both(within('M60 64H78V74H60Z', circle(69, 64, 7, '#fff') + circle(70, 65.5, 4, ink)) +
      line('M61.5 64H76.5', 3, ink));
    const petals = [0, 72, 144, 216, 288].map(angle => dot(80, 21, 6.5, 9, '#fff6c9', `transform="rotate(${angle} 80 29)"`));
    const pot = area('M46 124H114L105 168H55Z', '#d9622f') + area('M46 124H70L75 168H55Z', '#ec7a45') +
      area('M46.5 128H113.5L112.5 133H47.5Z', '#b94a19', 'opacity=".5"') + box(40, 113, 80, 15, 5, '#f28a55');
    return ground('#ff9db4') + circle(80, 84, 60, '#ffb4c6') + arms + trunk + spines + eyes +
      line('M72 81H88', 3.4, ink) + petals.join('') + circle(80, 29, 5.5, '#ffb52e') + pot;
  },

  /** A toad under a toadstool. */
  jebochka() {
    const skin = 'M22 108C18 82 32 68 46 65C42 40 74 36 78 58H82C86 36 118 40 114 65C128 68 142 82 138 108' +
      'C136 136 110 148 80 148C50 148 24 136 22 108Z';
    const cap = 'M44 40C44 8 116 8 116 40C116 50 44 50 44 40Z';
    const clouds = area('M-4 56C-4 44 12 40 18 48C26 40 40 46 38 58C38 62 -4 62 -4 56Z', '#fff', 'opacity=".9"') +
      area('M124 36C124 26 136 22 142 28C150 20 166 28 164 40C164 44 124 44 124 36Z', '#fff', 'opacity=".9"');
    const body = within(skin, area(skin, '#4fae49') + area(skin, '#77cf5f', 'transform="translate(-6 -7)"') +
      dot(80, 152, 46, 34, '#dff5bd'));
    const eyes = both(circle(60, 62, 14.5, '#fff') + dot(62, 64, 9, 9.5, '#1d2b1b') + circle(58.5, 60, 3.4, '#fff') +
      circle(65, 68.5, 1.7, '#fff') + dot(39, 104, 9, 6, '#ff9d8a', 'opacity=".8"'));
    const spots = dot(66, 25, 8, 6.5, '#fff') + dot(92, 20, 6, 4.5, '#fff') + dot(100, 38, 7, 5, '#fff') +
      dot(48, 40, 6, 5, '#fff') + dot(80, 41, 5, 4, '#fff');
    const toadstool = box(68, 36, 24, 26, 8, '#fff3dc') +
      within(cap, area(cap, '#c62a35') + area(cap, '#f2474d', 'transform="translate(-5 -5)"') + spots);
    return ground('#7fd0fb') + clouds + body + eyes + line('M75 88V90M85 88V90', 3.4, '#2f7a33') +
      line('M50 101Q58 111 80 111Q102 111 110 101', 4.2, '#24592a') + toadstool;
  },

  /** An evening at the sea. */
  ileacoool() {
    const [skyDef, sky] = fade([[0, '#2b1a66'], [0.36, '#8c2b8e'], [0.56, '#ff5c7f'], [0.68, '#ffb066']]);
    const [sunDef, sun] = fade([[0, '#fff28a'], [1, '#ff6d6d']]);
    const [seaDef, sea] = fade([[0, '#7a2a86'], [1, '#241352']]);
    const dark = '#1a0d33';
    const leaf = (angle, l) => area(`M0 0C${l * 0.3} -13 ${l * 0.75} -11 ${l} 7C${l * 0.7} -1 ${l * 0.35} -2 0 0Z`, dark,
      `transform="translate(116 58) rotate(${angle})"`);
    const leaves = [[-168, 44], [-140, 42], [-98, 32], [-48, 36], [-14, 40], [22, 34]].map(([angle, l]) => leaf(angle, l));
    const glitter = [[72, 113, 62, '#ffd27a'], [66, 121, 44, '#ffab70'], [80, 129, 36, '#ff8a7c'], [68, 137, 24, '#e0609a']]
      .map(([x, y, width, color]) => box(x - width / 2, y, width, 3.6, 1.8, color));
    // A gradient fits itself to what it fills: the stripes go from the top of the sky to the horizon once more.
    const stripes = within('M30 82A42 42 0 0 0 114 82Z', area('M0 83H160V86H0ZM0 91H160V95H0ZM0 100H160V106H0Z', sky));
    return skyDef + sunDef + seaDef + ground(sky) + star(34, 30, 6) + star(58, 18, 4) + star(20, 58, 4, '#ffd9ec') +
      circle(72, 82, 42, sun) + stripes + area('M0 108H160V160H0Z', sea) + glitter.join('') +
      area('M118 160C126 126 124 90 113 58L119 56C133 90 136 128 132 160Z', dark) + leaves.join('') +
      circle(114, 62, 4, dark) + circle(121, 63, 4, dark) + area('M104 160Q128 146 160 150V160Z', dark);
  },

  /** A ninja with a sword on the back, in front of the moon. */
  soygamemaestro() {
    const [skyDef, sky] = fade([[0, '#15224f'], [0.7, '#3f63b8'], [1, '#6fa4e8']]);
    const crater = (x, y, r) => circle(x, y, r, '#efe0ac');
    const moon = circle(80, 72, 47, '#fdf3cf') + crater(98, 52, 8) + crater(58, 88, 6) + crater(106, 86, 5) + crater(62, 48, 4.5);
    const hills = area('M0 126C24 114 44 116 62 124C88 112 124 112 160 130V160H0Z', '#101a3c') +
      area('M0 142C40 128 110 130 160 144V160H0Z', '#0a1129');
    const sword = area('M74.5 40H85.5V146L80 156L74.5 146Z', '#e8efff') + area('M80 40H85.5V146L80 156Z', '#9fb3e3') +
      box(75.5, 14, 9, 24, 3, '#9b5230') + line('M76 20L84 24M76 27L84 31', 2, '#6e3519') + circle(80, 11.5, 6, '#ffb73a') +
      box(63, 36, 34, 7.5, 3.7, '#ffb73a') + box(63, 40, 34, 3.5, 1.7, '#e0912a');
    const ninja = area('M66 82C54 94 50 118 47 132C62 140 98 140 113 132C110 118 106 94 94 82Z', '#1a2142') +
      area('M66 82C54 94 50 118 47 132C54 135.5 62 137 70 138C66 118 68 96 74 82Z', '#2b3666') +
      area('M80 44C91 50 98 60 97 72C96 84 88 88 80 88C72 88 64 84 63 72C62 60 70 50 80 44Z', '#1a2142') +
      area('M80 44C70 50 62 60 63 72C64 82 69 86 75 87.5C70 74 71 58 80 44Z', '#2b3666');
    const scarf = area('M63 80Q80 92 97 80L98 88Q80 100 62 88Z', '#ff4757') +
      area('M66 86C52 82 42 92 24 82C30 96 46 102 62 94Z', '#ff4757') +
      area('M64 90C52 96 44 108 30 106C40 116 56 110 67 95Z', '#d92f45');
    return skyDef + ground(sky) + star(26, 44, 6) + star(136, 34, 7) + star(118, 16, 4) + star(20, 84, 4) +
      circle(44, 22, 1.8, '#fff') + circle(142, 72, 1.8, '#fff') + moon + hills +
      group('rotate(36 80 88)', sword) + ninja + scarf;
  },

  /** A helmet from the future. */
  va0ne() {
    const [visorDef, visor] = fade([[0, '#19e3ff'], [0.5, '#7a5cff'], [1, '#ff3fa4']], { at: 'x1="0" y1="0" x2="1" y2=".25"' });
    const [glowDef, glow] = fade([[0, '#ff3fa4'], [1, '#19e3ff']], { at: 'x1="0" y1="0" x2="1" y2="1"' });
    const shell = 'M36 82C36 44 56 24 80 24C104 24 124 44 124 82L119 114C115 130 101 138 80 138C59 138 45 130 41 114Z';
    const glass = 'M43 72C58 62 102 62 117 72L113 99C100 111 60 111 47 99Z';
    const dark = '#0f0b1d';
    const helmet = within(shell, area(shell, '#aab2d1') + area(shell, '#f1f3fb', 'transform="translate(-9 -4)"') +
      area('M75 20H85V64H75Z', '#ff3fa4') + area('M80 20H85V64H80Z', '#d6258a'));
    const window = area(glass, dark, `stroke="${dark}" stroke-width="7" stroke-linejoin="round"`) +
      within(glass, area(glass, visor) + area('M56 58H72L58 114H42Z', '#fff', 'opacity=".5"') +
        area('M78 58H83L69 114H64Z', '#fff', 'opacity=".4"'));
    return visorDef + glowDef + ground('#17122b') +
      circle(80, 80, 66, 'none', `stroke="${glow}" stroke-width="5"`) + circle(80, 80, 66, '#231a42') +
      area('M44 160C46 140 58 130 80 130C102 130 114 140 116 160Z', dark) + helmet + window +
      both(box(30, 80, 13, 26, 6, '#5a6390') + box(33, 85, 5, 16, 2.5, '#19e3ff')) +
      line('M66 120H94M70 128H90', 4, '#5a6390');
  },

  /** A woman with her eyes closed, far away from here. */
  valya() {
    const [skyDef, sky] = fade([[0, '#ff8ad8'], [0.45, '#8a45d6'], [1, '#22124f']],
      { kind: 'radialGradient', at: 'cx=".5" cy=".5" r=".75"' });
    const [hairDef, hair] = fade([[0, '#2a1763'], [0.6, '#5b2ba6'], [1, '#e356c4']]);
    const strands = 'M80 26C50 24 36 48 38 78C39 100 26 112 14 126C22 150 50 160 80 160' +
      'C110 160 138 150 146 126C134 112 121 100 122 78C124 48 110 24 80 26Z';
    const halo = circle(80, 74, 66, 'none', 'stroke="#ffe9a8" stroke-width="2" stroke-dasharray="2 9" stroke-linecap="round"') +
      circle(80, 74, 58, 'none', 'stroke="#ffe9a8" stroke-width="2.6"');
    const neck = area('M52 160C54 142 66 134 80 134C94 134 106 142 108 160Z', '#ffcdb8') +
      area('M71 112H89V134C89 142 71 142 71 134Z', '#f0ab95');
    const edge = 'M80 40C62 42 52 54 50 84C46 74 44 58 52 46C62 34 98 34 108 46C116 58 114 74 110 84C108 54 98 42 80 40Z';
    const fringe = area(edge, '#2a1763') + area('M80 40C74 58 62 66 51 70C50 52 62 40 80 40Z', '#3a2180') +
      area('M80 40C86 58 98 66 109 70C110 52 98 40 80 40Z', '#2a1763');
    const eyes = both(line('M60 88Q67 94 74 88', 3.2, '#4a2358') + line('M61 89.5L58.5 92.5M64.5 92L63.5 95.5', 2.3, '#4a2358') +
      line('M60 78Q66 74.5 73 77', 2.4, '#7a4a7a') + dot(60, 99, 6, 3.6, '#ff9d9d', 'opacity=".7"'));
    const jewel = area('M80 56C84 60 86 64 86 67A6 6 0 0 1 74 67C74 64 76 60 80 56Z', '#ffd45e') + circle(80, 67, 2.4, '#fff6d0');
    const glitter = [[32, 140], [128, 118], [50, 146]].map(([x, y]) => circle(x, y, 1.7, '#fff')).join('');
    return skyDef + hairDef + ground(sky) + halo + star(26, 34, 8, '#fff6d0') + star(137, 44, 9, '#fff6d0') + star(130, 100, 5) +
      area(strands, hair) + neck + area('M54 74C54 50 106 50 106 74C106 100 94 120 80 120C66 120 54 100 54 74Z', '#ffdccb') +
      fringe + eyes + line('M75 106Q80 109.5 85 106', 3, '#d8546f') + line('M80 92V97', 2.2, '#eab09c') + jewel +
      star(40, 128, 5) + star(118, 132, 6) + glitter;
  },

  /** A gardener with a straw hat. */
  michurin() {
    const face = 'M50 60H110C113 92 104 112 80 112C56 112 47 92 50 60Z';
    const beard = 'M47 76C40 112 54 146 80 148C106 146 120 112 113 76C110 88 104 94 96 93C90 90 70 90 64 93C56 94 50 88 47 76Z';
    const crown = 'M44 54C44 16 116 16 116 54C100 59 60 59 44 54Z';
    const hair = '#b9632f', straw = '#dfae48';
    let shirt = ground('#4fae72') + box(0, 134, 160, 8, 0, '#2f7f4f') + box(0, 150, 160, 8, 0, '#2f7f4f');
    for (let i = 0; i < 7; i++) shirt += box(12 + i * 22, 120, 9, 44, 0, '#2f7f4f');
    const garden = circle(142, 20, 17, '#ffe48a') + area('M0 112C24 96 48 100 70 110L160 100V160H0Z', '#a5d977') +
      area('M100 116C120 98 144 98 160 108V160H100Z', '#8fcb63');
    const whiskers = area(beard, hair) +
      area(beard, '#d07a3e', 'transform="translate(80 76) scale(.86 .9) translate(-80 -76)"') +
      line('M66 122Q68 132 74 138M94 122Q92 132 86 138M80 122V140', 3, hair);
    const looks = area('M71 100Q80 109 89 100Q80 103 71 100Z', '#8a2f2f') +
      area('M80 91C70 84 55 88 46 100C58 108 73 104 80 97C87 104 102 108 114 100C105 88 90 84 80 91Z', '#e79552') +
      dot(80, 84, 9, 7.5, '#e88f72') + dot(77, 81.5, 2.8, 2, '#f9c4ab') +
      both(dot(64, 75, 3.4, 3.8, '#3a2320') + line('M56 68Q63 63.5 71 68', 4.6, hair) +
        line('M54.5 76L51 74.5M54.5 79L51 80', 2, '#d9936f'));
    const brim = area('M6 58C20 48 50 52 80 52C110 52 140 48 154 58C150 70 116 66 80 66C44 66 10 70 6 58Z', '#eebf57') +
      area('M12 60C36 64 124 64 148 60C140 68 112 66 80 66C48 66 20 68 12 60Z', '#cf9a35');
    const hat = brim + area(crown, '#f8d67c') + within(crown, area('M90 18C104 24 106 42 100 60H120V18Z', '#e9bd5a')) +
      area('M44 44C60 50 100 50 116 44V54C100 59 60 59 44 54Z', '#d8483f') +
      within(crown, line('M46 37Q80 46 114 37M54 29Q80 37 106 29', 2, straw));
    const petals = [0, 60, 120, 180, 240, 300].map(angle => dot(112, 31, 4.5, 7, '#fff', `transform="rotate(${angle} 112 40)"`));
    return ground('#bfe6ff') + garden + within('M8 160C10 136 36 126 58 122H102C124 126 150 136 152 160Z', shirt) +
      area(face, '#f3b792') + both(dot(48, 82, 6, 9, '#e9a37c')) + whiskers + looks + hat +
      group('rotate(-24 118 40)', petals.join('') + circle(112, 40, 5, '#ffb52e'));
  },

  /** A letter, as everybody has who never chose a picture. */
  yaroslav() {
    const letter = 'M103 44V116H92.5V87H83L64.5 116H52L71.5 85.5C60.5 83 54.5 75.5 54.5 65.5C54.5 51.5 64.5 44 80 44Z' +
      'M92.5 53H80.5C70.5 53 65.5 57.5 65.5 65.5C65.5 73.5 70.5 78 80.5 78H92.5Z';
    return ground('#4c9a3f') + area(letter, '#fff', 'fill-rule="evenodd"');
  },
};
