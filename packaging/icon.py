from PIL import Image, ImageDraw, ImageFilter
import math, random, sys
from pathlib import Path

D = Path(sys.argv[1])
D.mkdir(exist_ok=True)
s = 2
im = Image.new("RGBA", (s * 1024, s * 1024))
d = ImageDraw.Draw(im)


def box(coords):
    return tuple(round(v * s) for v in coords)


def circle(x, y, r, color):
    d.ellipse(box((x - r, y - r, x + r, y + r)), fill=color)


def line(p, color, w):
    d.line(box(p), fill=color, width=max(1, round(w * s)))


base = box((60, 60, 964, 964))
d.rounded_rectangle(box((69, 90, 952, 968)), 202 * s, fill="#00000039")
im = im.filter(ImageFilter.GaussianBlur(20 * s))
d = ImageDraw.Draw(im)
d.rounded_rectangle(base, 204 * s, fill="#173F36")
# A softly figured spruce soundboard, inlaid rings, six strings and a pick.
layer = Image.new("RGBA", im.size)
a = ImageDraw.Draw(layer)
a.rounded_rectangle(base, 204 * s, fill="#f5b569")
mask = layer.getchannel("A")
rng = random.Random(895)
for p in range(60, 965, 2):
    val = (
        rng.uniform(-5, 6)
        + math.cos(0.045 * p) * 2.7
        + math.sin(p * 0.096) * 1.5
        - (p - 60) * 0.021
    )
    a.line(
        box((44, p, 985, p)),
        fill=(int(249 + val * 0.58), int(192 + val * 1.6), int(118 + val * 1.75)),
        width=2 * s,
    )
im.paste(layer, (0, 0), mask)
d = ImageDraw.Draw(im)
# Offset circle, concentric binding and a warm shadow underneath the strings.
for r, c in [
    (325, "#653525"),
    (317, "#f4ba73"),
    (308, "#183e34"),
    (278, "#f8c780"),
    (268, "#703c29"),
    (259, "#f8c780"),
    (250, "#4f271f"),
    (243, "#1d2622"),
]:
    circle(469, 493, r, c)
for i in range(6):
    y = 355 + i * 55
    line((60, y + 7, 963, y + 7), "#633421", 10 - i * 0.83)
    line((60, y, 963, y), "#ffebbb", 9 - i * 0.94)
# Asymmetric rounded triangular plectrum with a pressed rosette.
for cx, cy, col in [(735, 751, "#64331f"), (732, 733, "#1a5044")]:
    p = []
    for j in range(420):
        t = 2 * math.pi * j / 420
        r = 152 * (1 + 0.125 * math.cos(3 * t + 0.94))
        p.extend((cx + r * math.cos(t), cy + r * 1.06 * math.sin(t)))
    d.polygon(box(p), fill=col)
for r, c in [(47, "#f2bd7b"), (32, "#1a5044"), (15, "#f2bd7b")]:
    circle(727, 728, r, c)
for j in [16, 32, 128, 256, 512]:
    for p in (1, 2):
        im.resize((j * p, j * p), Image.Resampling.LANCZOS).save(
            D / (f"icon_{j}x{j}" + ("@2x" if p == 2 else "") + ".png")
        )
