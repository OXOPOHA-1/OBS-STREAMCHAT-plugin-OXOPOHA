#!/usr/bin/env python3
"""The pictures of the README (docs/images), for one language.

    python web/dev/readme-pictures.py ru --engine 4986 --mock 8101 [--only obs,styles,live,panel,editor,settings,write,all]

Needs Pillow, numpy and ffmpeg, a real engine whose language is set to the same one
(stream-chat-app --data <empty folder> --port 4986), and the mock in front of it:
node web/dev/mock-server.mjs --port 8101 --real-pics --engine 4986 --ignore-stdin

The chat in the pictures is the program's own sample chat (crates/server/samples). Behind it is a calm colour of
middle brightness: dark, light and glass chats can all be seen on it.
"""
import argparse, io, json, subprocess, tempfile, urllib.parse, urllib.request
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parents[2]
WIDTH = 1640  # twice the width in the README
PAGE, WORDS = '#1b1f28', '#b4bcc9'
CAPTIONS = {
    'ru': ('Зрители видят на стриме', 'Вы видите в OBS'),
    'en': ('Viewers see on stream', 'You see in OBS'),
    'uk': ('Глядачі бачать на стрімі', 'Ви бачите в OBS'),
}
STYLES = 'plates,liquid,messenger,sticker,serif,stars,labels,mochi,tinted,headline,plush,pastel'.split(',')
# style, size of the chat, size of the text, how busy, seconds before the film begins
LIVE = [('orbit', '840,500', 118, 'calm', 14), ('popups', '900,536', 135, 'busy', 7),
        ('emote-rain', '700,417', 100, 'busy', 12), ('gravity', '840,500', 118, 'calm', 14),
        ('danmaku', '900,536', 135, 'busy', 9), ('walkers', '900,536', 125, 'calm', 12)]
# One colour behind the films: a gradient leaves stains where something has moved away.
FLAT, FPS, SECONDS, QUALITY = '#62768e', 10, 6, 50


def backdrop(width, height):
    y, x = np.mgrid[0:height, 0:width].astype(np.float32)
    x, y = x / width, y / height
    picture = np.zeros((height, width, 3), np.float32) + np.array((100, 120, 144), np.float32)
    for cx, cy, r, colour, much in [(.1, .05, .45, (116, 136, 160), .9), (.95, .15, .5, (96, 116, 148), .85),
                                    (.15, 1, .5, (78, 126, 134), .8), (.9, 1, .45, (92, 108, 136), .8)]:
        k = np.exp(-(((x - cx) * width / height) ** 2 + (y - cy) ** 2) / (2 * r * r))[..., None] * much
        picture = picture * (1 - k) + np.array(colour, np.float32) * k
    picture += np.random.default_rng(1).normal(0, 1.1, (height, width, 1))
    return Image.fromarray(picture.clip(0, 255).astype(np.uint8))


def ask(url, body=None, kind='application/json'):
    data = json.dumps(body).encode() if isinstance(body, dict) else body
    return urllib.request.urlopen(urllib.request.Request(url, data, {'Content-Type': kind} if data else {})).read()


def rounded(size, radius):
    mask = Image.new('L', (size[0] * 4, size[1] * 4), 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, size[0] * 4 - 1, size[1] * 4 - 1), radius * 4, fill=255)
    return mask.resize(size, Image.LANCZOS)


def grid(cells, columns, gap, edge, radius, names=(), letters=22):
    """Pictures of one size, side by side, each with its name below; `WIDTH` wide in the end."""
    w, h = cells[0].size
    foot = letters + 18 if names else 0
    rows = -(-len(cells) // columns)
    page = Image.new('RGB', (edge * 2 + columns * w + (columns - 1) * gap, edge * 2 + rows * (h + foot) + (rows - 1) * gap), PAGE)
    mask, draw = rounded((w, h), radius), ImageDraw.Draw(page)
    font = ImageFont.truetype('seguisb.ttf', letters)
    for i, cell in enumerate(cells):
        x, y = edge + i % columns * (w + gap), edge + i // columns * (h + foot + gap)
        page.paste(cell, (x, y), mask)
        if names:
            draw.text((x + w / 2, y + h + 10), names[i], WORDS, font=font, anchor='ma')
    return page


def main():
    args = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    args.add_argument('lang', choices=CAPTIONS)
    args.add_argument('--engine', type=int, default=4986)
    args.add_argument('--mock', type=int, default=8101)
    args.add_argument('--only', default='obs,styles,live,panel,editor,settings,write,all')
    args.add_argument('--out', type=Path, default=ROOT / 'docs' / 'images')
    args = args.parse_args()
    lang, engine, mock = args.lang, f'http://127.0.0.1:{args.engine}', f'http://127.0.0.1:{args.mock}'
    scratch = Path(tempfile.mkdtemp(prefix='readme-'))
    wanted = args.only.split(',')

    def upload(width, height):
        file = io.BytesIO()
        backdrop(width, height).save(file, 'WEBP', quality=92)
        return json.loads(ask(engine + '/api/upload', file.getvalue(), 'image/webp'))['image']['url']

    def still(style, width, height, scale, what, behind):
        q = dict(style=style, w=width, h=height, set=what, behind=behind)
        if scale:
            q['scale'] = scale
        return Image.open(io.BytesIO(ask(engine + '/api/styles/picture?' + urllib.parse.urlencode(q)))).convert('RGB')

    def page(name, url, width, height, wait='4500', script=None, scale=2):
        file = scratch / (name + '.png')
        order = ['node', ROOT / 'web/dev/shot.mjs', '--url', mock + url, '--out', file, '--width', width, '--height', height,
                 '--scale', scale, '--wait', wait, '--profile', scratch / ('edge-' + name)]
        subprocess.run([str(x) for x in order + (['--eval', script] if script else [])], check=True, capture_output=True)
        return Image.open(file).convert('RGB')

    def dock(**look):
        usual = dict(theme='dark', bg='', ink='', accent='', look='', time=True, avatars=False)
        ask(mock + '/api/prefs', {'dock': {**usual, **look}})

    def save(picture, name, quality=86):
        if picture.width > WIDTH:
            picture = picture.resize((WIDTH, round(picture.height * WIDTH / picture.width)), Image.LANCZOS)
        file = args.out / f'{name}-{lang}.webp'
        picture.save(file, quality=quality, method=6)
        print(file.name, picture.size, file.stat().st_size // 1024, 'KB')

    if 'obs' in wanted:
        dock()
        left = still('plates', 1072, 1480, 2, 'chat', upload(1072, 1480))
        right = page('obs', f'/dock?scenario=readme-{lang}&lang={lang}', 360, 740)
        edge, gap, top = 48, 56, 92
        picture = Image.new('RGB', (edge * 2 + gap + left.width + right.width, top + left.height + edge), PAGE)
        draw, font = ImageDraw.Draw(picture), ImageFont.truetype('seguisb.ttf', 27)
        for x, cell, words in zip((edge, edge + left.width + gap), (left, right), CAPTIONS[lang]):
            picture.paste(cell, (x, top), rounded(cell.size, 28))
            draw.text((x + 6, top - 52), words, WORDS, font=font)
        save(picture, 'obs')

    if 'styles' in wanted or 'all' in wanted:
        names = {one['id']: one['name'] for one in json.loads(ask(engine + '/api/styles'))['presets']}
        with ThreadPoolExecutor(3) as side:
            if 'styles' in wanted:
                behind = upload(540, 600)
                cells = list(side.map(lambda one: still(one, 540, 600, 1.25, 'chat', behind), STYLES))
                save(grid(cells, 4, 26, 34, 24, [names[one] for one in STYLES], 27), 'styles')
            if 'all' in wanted:
                behind = upload(600, 420)
                cells = list(side.map(lambda one: still(one, 600, 420, None, 'thumb', behind).resize((300, 210), Image.LANCZOS), names))
                save(grid(cells, 5, 18, 34, 14, list(names.values()), 20), 'all', 80)

    if 'panel' in wanted:
        cells = []
        for name, look in [('blue', {'theme': 'blue'}), ('beige', {'theme': 'beige'}), ('stream', {'theme': 'violet', 'look': 'stream'})]:
            source = json.loads(ask(mock + '/api/chat-sources'))['sources'][0]['id']
            ask(mock + '/api/chat-sources', {'id': source, 'style': 'mochi'})
            dock(**look)
            cells.append(page(name, f'/dock?scenario=readme-{lang}&lang={lang}', 350, 640))
        dock()
        save(grid(cells, 3, 44, 44, 28), 'panel')

    if 'editor' in wanted:
        dock()
        source = json.loads(ask(mock + '/api/chat-sources'))['sources'][0]['id']
        url = f'/settings?scenario=empty&embedded=1&lang={lang}&chats=1#look'
        press = ("const press = i => document.querySelectorAll('.lk-main-tabs button')[i].click(), rest = ms => new Promise(r => setTimeout(r, ms)),"
                 " to = async id => { document.querySelector('.lk-panel [data-nav=\"' + id + '\"]').click(); await rest(700); },"
                 " down = () => { const at = document.querySelector('.lk-sheets').getBoundingClientRect().top; scrollBy(0, at - document.querySelector('.lk-main-tabs').getBoundingClientRect().bottom - 14); };")
        cells = []
        for name, style, size, script in [
            ('list', 'sticker', (460, 420), "(async () => { await rest(900); document.querySelector('.lk-style.on').closest('.lk-section').scrollIntoView(); await rest(1500); })()"),
            ('part', 'liquid', (460, 420), "(async () => { press(1); await rest(900); await to('parts'); await to('part.frame'); down(); await rest(1500); })()"),
            ('motion', 'plush', (460, 420), "(async () => { press(1); await rest(900); await to('motion'); document.querySelector('.arrive-jelly').closest('button').click(); down(); await rest(1500); })()"),
        ]:
            ask(mock + '/api/chat-sources', dict(id=source, style=style, width=size[0], height=size[1], zoom=100))
            cells.append(page(name, url, 350, 760, '4500', press + script))
        save(grid(cells, 3, 44, 44, 28), 'editor')

    if 'settings' in wanted:
        dock()
        cells = [page('set-' + (at or 'all'), '/settings?scenario=' + ('busy' if at == 'channels' else 'readme-' + lang) + f'&embedded=1&lang={lang}' + (at and '#' + at), 350, 640)
                 for at in ('', 'channels', 'dockprefs')]
        save(grid(cells, 3, 44, 44, 28), 'settings')

    if 'write' in wanted:
        dock()
        url = f'/dock?scenario=readme-{lang}&lang={lang}&account=in'
        rest = 'const rest = ms => new Promise(r => setTimeout(r, ms));'
        cells = [page('write-' + name, url, 350, 640, script=rest + '(async () => {' + script + ' await rest(900); })()') for name, script in [
            ('command', "const i = document.querySelector('#cmp-text'); i.focus(); i.value = '/'; i.dispatchEvent(new Event('input', { bubbles: true }));"),
            ('emotes', "document.querySelector('.cmp-smile').click(); await rest(1500); document.querySelectorAll('.cmp-pick-head')[1].scrollIntoView();"),
            ('menu', "const m = document.querySelectorAll('.msg.platform-twitch')[1]; const b = m.getBoundingClientRect(); m.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: b.left + 150, clientY: b.top + 12 }));"),
        ]]
        save(grid(cells, 3, 44, 44, 28), 'write')

    if 'live' in wanted:
        films = [scratch / f'{style}.mkv' for style, *_ in LIVE]
        jobs = [subprocess.Popen([str(x) for x in ['node', ROOT / 'web/dev/record.mjs', '--engine', args.engine, '--style', style, '--size', size,
                '--zoom', zoom, '--behind', FLAT, '--stream', pace, '--wait', wait, '--secs', SECONDS, '--fps', FPS, '--out', film]])
                for (style, size, zoom, pace, wait), film in zip(LIVE, films)]
        assert not any(job.wait() for job in jobs)
        # The cells are films, the page around them with holes for them is a picture on top.
        w, h, gap, edge = 516, 307, 20, 28
        frame = grid([Image.new('RGB', (w, h))] * 6, 2, gap, edge, 18).convert('RGBA')
        holes, mask = Image.new('L', frame.size, 255), rounded((w, h), 18)
        places = [(edge + i % 2 * (w + gap), edge + i // 2 * (h + gap)) for i in range(6)]
        for place in places:
            holes.paste(Image.eval(mask, lambda v: 255 - v), place)
        frame.putalpha(holes)
        frame.save(scratch / 'frame.png')
        steps = [f'color=c=black:s={frame.width}x{frame.height}:r={FPS}:d={SECONDS}[p0]']
        for i, (x, y) in enumerate(places):
            # The file has its times in whole milliseconds, which would show some frames twice.
            steps += [f'[{i}:v]setpts=N/{FPS}/TB,scale={w}:{h}:flags=lanczos,setsar=1[c{i}]', f'[p{i}][c{i}]overlay={x}:{y}:shortest=1[p{i + 1}]']
        steps.append('[p6][6:v]overlay=0:0[out]')
        order = ['ffmpeg', '-v', 'error'] + [x for film in films for x in ('-i', film)] + ['-i', scratch / 'frame.png']
        order += ['-filter_complex', ';'.join(steps), '-map', '[out]', '-t', SECONDS, scratch / 'live-%03d.png']
        subprocess.run([str(x) for x in order], check=True)
        shown = [Image.open(one).convert('RGB') for one in sorted(scratch.glob('live-*.png'))]
        file = args.out / f'live-{lang}.webp'
        shown[0].save(file, save_all=True, append_images=shown[1:], duration=1000 // FPS, loop=0, quality=QUALITY, method=4)
        print(file.name, frame.size, len(shown), 'pictures', file.stat().st_size // 1024, 'KB')


main()
