"""
產生程式圖示：  python scripts/make_icon.py
產出：assets/icon.ico（16~256 各尺寸）與 assets/icon.png

圖案是「對位圓 + 節拍長條」。每個尺寸各自重畫，小尺寸用較粗的線、較少的長條，
縮到工作列大小才不會糊成一團。
"""
from pathlib import Path

from PIL import Image, ImageDraw

OUT = Path(__file__).resolve().parent.parent / "assets"
SIZES = (16, 20, 24, 32, 40, 48, 64, 128, 256)
SS = 8                                         # 超取樣倍率
TOP, BOTTOM = (38, 50, 92), (14, 124, 138)     # 底色漸層：深藍 -> 青綠
RING, BARS = (255, 255, 255), (255, 196, 77)


def draw(size):
    n = size * SS
    grad = Image.new("RGB", (1, n))
    for y in range(n):
        t = y / (n - 1)
        grad.putpixel((0, y), tuple(round(a + (b - a) * t) for a, b in zip(TOP, BOTTOM)))
    mask = Image.new("L", (n, n), 0)
    ImageDraw.Draw(mask).rounded_rectangle((0, 0, n - 1, n - 1), radius=n * 0.22, fill=255)
    img = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    img.paste(grad.resize((n, n)), (0, 0), mask)

    d = ImageDraw.Draw(img)
    small = size <= 24
    c, r = n / 2, n * (0.40 if small else 0.36)
    d.ellipse((c - r, c - r, c + r, c + r), outline=RING,
              width=round(n * (0.095 if small else 0.06)))
    heights = (0.20, 0.36, 0.20) if small else (0.14, 0.30, 0.42, 0.24, 0.14)
    w = n * (0.10 if small else 0.062)
    gap = n * (0.155 if small else 0.105)
    for i, h in enumerate(heights):
        x = c + (i - (len(heights) - 1) / 2) * gap
        d.rounded_rectangle((x - w / 2, c - n * h / 2, x + w / 2, c + n * h / 2),
                            radius=w / 2, fill=BARS)
    return img.resize((size, size), Image.LANCZOS)


if __name__ == "__main__":
    OUT.mkdir(exist_ok=True)
    imgs = [draw(s) for s in SIZES]
    imgs[-1].save(OUT / "icon.png")
    imgs[-1].save(OUT / "icon.ico", sizes=[(s, s) for s in SIZES], append_images=imgs[:-1])
    print("wrote", OUT / "icon.ico")
