"""Makes the pictures of the plugin from the large PNG files of render.mjs: cut to size and packed as WebP.

    python pack.py <folder with the PNG files> <folder of the finished pictures>

Needs Pillow. An emote is 128 px high, all its frames are cut alike; a person is 160 x 160.
"""

import sys
from pathlib import Path

from PIL import Image

HEIGHT = 128
FACE = 160
# Empty space around an emote, so that its outline is smooth at the edge.
MARGIN = 1
FRAME_MS = 50


def visible(image, above):
    """The alpha channel without everything that is as good as invisible."""
    return image.getchannel("A").point(lambda alpha: alpha if alpha > above else 0)


def cut(frames):
    boxes = [visible(frame, 24).getbbox() for frame in frames]
    left, top = (min(box[i] for box in boxes) for i in (0, 1))
    right, bottom = (max(box[i] for box in boxes) for i in (2, 3))
    scale = (HEIGHT - 2 * MARGIN) / (bottom - top)
    width = round((right - left) * scale) + 2 * MARGIN
    margin = MARGIN / scale
    area = tuple(round(side) for side in (left - margin, top - margin, right + margin, bottom + margin))
    small = [frame.crop(area).resize((width, HEIGHT), Image.Resampling.LANCZOS) for frame in frames]
    for frame in small:
        frame.putalpha(visible(frame, 3))
    return small


def pack_emote(files, target):
    frames = cut([Image.open(file).convert("RGBA") for file in files])
    first, more = frames[0], frames[1:]
    how = {"method": 6, "use_sharp_yuv": True}
    if more:
        how |= {"save_all": True, "append_images": more, "duration": FRAME_MS, "loop": 0, "minimize_size": True}
        first.save(target, "WEBP", quality=74, alpha_quality=70, **how)
    else:
        first.save(target, "WEBP", quality=93, alpha_quality=100, **how)


def pack_face(file, target):
    face = Image.open(file).convert("RGB").resize((FACE, FACE), Image.Resampling.LANCZOS)
    face.save(target, "WEBP", quality=90, method=6, use_sharp_yuv=True)


def main():
    source, target = (Path(argument) for argument in sys.argv[1:3])
    emotes = {}
    for file in sorted(source.glob("*.png")):
        name, _, frame = file.stem.rpartition("-")
        if frame.isdigit():
            emotes.setdefault(name, []).append(file)
        else:
            pack_face(file, target / f"{file.stem}.webp")
    for name, files in emotes.items():
        pack_emote(files, target / f"{name}.webp")
    for file in sorted(target.glob("*.webp")):
        print(f"{file.name:22}{file.stat().st_size:8}")


main()
