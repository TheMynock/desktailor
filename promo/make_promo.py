"""Make GitHub and promo images from the screenshots in C:/Users/mynoc/Pictures/Screenshots.

Run from the project folder:
    python promo/make_promo.py

Outputs go to promo/. Edit the layout numbers or the words below to tweak.
"""

import os

from PIL import Image, ImageDraw, ImageFilter, ImageFont

SRC = r"C:\Users\mynoc\Pictures\Screenshots"
OUT = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(OUT)
FONT_DIR = r"C:\Windows\Fonts"
REPO_URL = "github.com/TheMynock/desktailor"

FONTS = {
    "regular": "segoeui.ttf",
    "semibold": "seguisb.ttf",
    "bold": "segoeuib.ttf",
    "light": "segoeuil.ttf",
}

DARK = {
    "name": "dark",
    "top": (7, 11, 18),
    "bottom": (15, 23, 37),
    "text": (244, 247, 251),
    "dim": (159, 176, 199),
    "accent": (76, 141, 255),
    "glow": (40, 95, 210),
    "border": (255, 255, 255, 26),
    "shadow": 150,
    "chip_fill": (22, 33, 52, 235),
    "chip_line": (76, 141, 255, 110),
}

LIGHT = {
    "name": "light",
    "top": (247, 249, 252),
    "bottom": (231, 237, 246),
    "text": (11, 20, 36),
    "dim": (77, 91, 112),
    "accent": (37, 99, 235),
    "glow": (178, 203, 247),
    "border": (15, 25, 45, 34),
    "shadow": 60,
    "chip_fill": (255, 255, 255, 240),
    "chip_line": (37, 99, 235, 90),
}


def font(size, weight="regular"):
    return ImageFont.truetype(os.path.join(FONT_DIR, FONTS[weight]), size)


def shot(name):
    return Image.open(os.path.join(SRC, name)).convert("RGBA")


def vgradient(w, h, top, bottom):
    strip = Image.new("RGB", (1, h))
    for y in range(h):
        t = y / max(1, h - 1)
        strip.putpixel((0, y), tuple(round(top[i] + (bottom[i] - top[i]) * t) for i in range(3)))
    return strip.resize((w, h)).convert("RGBA")


def comp(base, layer, x, y):
    """Alpha-composite layer on base at (x, y), clipping at the edges."""
    x0, y0 = max(0, x), max(0, y)
    x1, y1 = min(base.width, x + layer.width), min(base.height, y + layer.height)
    if x1 <= x0 or y1 <= y0:
        return
    base.alpha_composite(layer.crop((x0 - x, y0 - y, x1 - x, y1 - y)), (x0, y0))


def glow_layer(size, color, alpha):
    """A soft round glow, with room around it so the blur is not clipped."""
    pad = size // 2
    layer = Image.new("RGBA", (size + pad * 2, size + pad * 2), (0, 0, 0, 0))
    d = ImageDraw.Draw(layer)
    d.ellipse([pad, pad, pad + size - 1, pad + size - 1], fill=(*color, alpha))
    return layer.filter(ImageFilter.GaussianBlur(size // 5))


def background(w, h, theme, glow_corner="tr", glow_size=0.75):
    bg = vgradient(w, h, theme["top"], theme["bottom"])
    size = int(max(w, h) * glow_size)
    dark = theme["name"] == "dark"
    glow = glow_layer(size, theme["glow"], 105 if dark else 130)
    cx = w - size // 5 if "r" in glow_corner else size // 5
    cy = size // 6 if "t" in glow_corner else h - size // 6
    comp(bg, glow, cx - glow.width // 2, cy - glow.height // 2)
    if not dark:
        # A second glow at the other corner keeps the background from falling flat.
        cx2 = size // 4 if "r" in glow_corner else w - size // 4
        cy2 = h - size // 4 if "t" in glow_corner else size // 4
        comp(bg, glow, cx2 - glow.width // 2, cy2 - glow.height // 2)
    return bg


def shadow_layer(w, h, radius, blur, dy, alpha):
    pad = blur * 2
    layer = Image.new("RGBA", (w + pad * 2, h + pad * 2), (0, 0, 0, 0))
    d = ImageDraw.Draw(layer)
    d.rounded_rectangle([pad, pad + dy, pad + w - 1, pad + h - 1 + dy], radius, fill=(0, 0, 0, alpha))
    layer = layer.filter(ImageFilter.GaussianBlur(blur))
    return layer, pad


def place(base, img, x, y, radius=14, theme=None, shadow=True, border=True, dy=12):
    """Paste a rounded image with a soft shadow and a thin edge."""
    theme = theme or DARK
    img = img.convert("RGBA")
    w, h = img.size
    if shadow:
        layer, pad = shadow_layer(w, h, radius, 22, dy, theme["shadow"])
        comp(base, layer, x - pad, y - pad)
    mask = Image.new("L", (w, h), 0)
    ImageDraw.Draw(mask).rounded_rectangle([0, 0, w - 1, h - 1], radius, fill=255)
    base.paste(img, (x, y), mask)
    if border:
        d = ImageDraw.Draw(base)
        d.rounded_rectangle([x, y, x + w - 1, y + h - 1], radius, outline=theme["border"], width=1)


def scaled(name, w=None, h=None):
    img = shot(name)
    if w is not None:
        h = round(img.height * w / img.width)
    elif h is not None:
        w = round(img.width * h / img.height)
    return img.resize((w, h), Image.Resampling.LANCZOS)


def desktop(name, w):
    """The bottom-right part of a full desktop shot: Settings, the bar and some wallpaper."""
    img = shot(name).crop((2045, 1150, 3840, 2160))
    h = round(img.height * w / img.width)
    return img.resize((w, h), Image.Resampling.LANCZOS)


def wrap(draw, text, fnt, max_w):
    words = text.split()
    lines, line = [], ""
    for word in words:
        test = (line + " " + word).strip()
        if draw.textlength(test, font=fnt) <= max_w or not line:
            line = test
        else:
            lines.append(line)
            line = word
    if line:
        lines.append(line)
    return lines


def paragraph(draw, xy, text, fnt, fill, max_w, line_gap=8):
    """Draw wrapped text. A newline in the text starts a new line at once."""
    x, y = xy
    for part in text.split("\n"):
        for line in wrap(draw, part, fnt, max_w):
            draw.text((x, y), line, font=fnt, fill=fill)
            y += fnt.size + line_gap
    return y


def bullets(draw, xy, items, fnt, theme, gap=16):
    x, y = xy
    for item in items:
        d = 7
        draw.rounded_rectangle([x, y + fnt.size * 0.45, x + d, y + fnt.size * 0.45 + d], 2, fill=theme["accent"])
        draw.text((x + d + 14, y), item, font=fnt, fill=theme["dim"])
        y += fnt.size + gap
    return y


def chips(draw, xy, items, fnt, theme, pad_x=20, pad_y=11, gap=14):
    x, y = xy
    for item in items:
        w = int(draw.textlength(item, font=fnt)) + pad_x * 2
        h = fnt.size + pad_y * 2
        draw.rounded_rectangle([x, y, x + w, y + h], h // 2, fill=theme["chip_fill"], outline=theme["chip_line"], width=1)
        draw.text((x + pad_x, y + pad_y - 2), item, font=fnt, fill=theme["text"])
        x += w + gap
    return y + fnt.size + pad_y * 2


def logo(size):
    path = os.path.join(ROOT, "assets", "desktailor.ico")
    try:
        ico = Image.open(path).convert("RGBA")
        ico.thumbnail((size, size), Image.Resampling.LANCZOS)
        return ico
    except Exception:
        badge = Image.new("RGBA", (size, size), (0, 0, 0, 0))
        d = ImageDraw.Draw(badge)
        d.rounded_rectangle([0, 0, size - 1, size - 1], size // 5, fill=(37, 99, 235, 255))
        d.text((size // 2, size // 2), "D", font=font(int(size * 0.62), "bold"), fill=(255, 255, 255, 255), anchor="mm")
        return badge


def brand(draw, x, y, theme, text_size=60, mark=56):
    mark_img = logo(mark)
    comp(draw._image, mark_img, x, y + (text_size - mark) // 2)
    draw.text((x + mark + 16, y), "Desktailor", font=font(text_size, "semibold"), fill=theme["text"])
    return x + mark + 16 + int(draw.textlength("Desktailor", font=font(text_size, "semibold")))


# --------------------------------------------------------------- images ----


def social(theme, desktop_name, filename):
    w, h = 1200, 630
    bg = background(w, h, theme, "tr")
    d = ImageDraw.Draw(bg)
    brand(d, 56, 54, theme, 58, 54)
    y = paragraph(d, (56, 140), "A configurable desktop bar\nfor Windows 10 and 11.", font(25, "regular"), theme["dim"], 430, 8)
    bullets(d, (56, y + 24), [
        "30+ built-in layouts, or make your own",
        "Full-length bars, docks or island pills",
        "Bars on any side, up to four per monitor",
        "Multi-monitor setups",
        "Title bar skins for other programs",
        "Music player and app mixer",
    ], font(19, "regular"), theme, gap=18)
    d.text((56, h - 54), REPO_URL, font=font(17, "regular"), fill=theme["dim"])
    pic = desktop(desktop_name, w=624)
    px, py = w - 56 - pic.width, (h - pic.height) // 2 + 8
    place(bg, pic, px, py, radius=14, theme=theme)
    bg.convert("RGB").save(os.path.join(OUT, filename))
    print("wrote", filename)


def readme_hero(theme, desktop_name, filename):
    w, h = 1280, 640
    bg = background(w, h, theme, "tr")
    d = ImageDraw.Draw(bg)
    brand(d, 56, 56, theme, 58, 54)
    y = paragraph(d, (56, 140), "A configurable desktop bar\nfor Windows 10 and 11.", font(24), theme["dim"], 440, 8)
    bullets(d, (56, y + 24), [
        "30+ built-in layouts, or make your own",
        "Full-length bars, docks or island pills",
        "Bars on any side, up to four per monitor",
        "Multi-monitor setups",
        "Title bar skins for other programs",
        "Music player, mixer and layout editor",
    ], font(18), theme, gap=16)
    d.text((56, h - 52), REPO_URL, font=font(16), fill=theme["dim"])
    pic = desktop(desktop_name, w=660)
    px, py = w - 56 - pic.width, 96
    place(bg, pic, px, py, radius=14, theme=theme)
    d.text((px, py + pic.height + 16), "Windows 11 layout, with the layout editor open.", font=font(16), fill=theme["dim"])
    bg.convert("RGB").save(os.path.join(OUT, filename))
    print("wrote", filename)


def showcase_bars():
    w, h = 1600, 900
    theme = DARK
    bg = background(w, h, theme, "tr")
    d = ImageDraw.Draw(bg)
    d.text((64, 46), "One bar, many looks — or make your own", font=font(52, "semibold"), fill=theme["text"])
    d.text((64, 116), "30+ built-in layouts, from Windows 11 and macOS to Windows XP, Amiga and classic gray.",
           font=font(21), fill=theme["dim"])
    d.text((64, h - 52), "Make bars full-length, docks or island pills. Put them on any side: up to four per monitor, with multi-monitor support.",
           font=font(17), fill=theme["dim"])
    rows = [
        ("desktailor_z5ypDmtebI.png", "Windows XP blue"),
        ("desktailor_xQO4WObFiH.png", "Windows 11 dark"),
        ("desktailor_u13pEI5FHb.png", "Rounded dark"),
        ("desktailor_a2zvfY0QFc.png", "Classic gray"),
        ("desktailor_ikyqeU4Qq2.png", "KDE Breeze"),
        ("desktailor_e7u9Aha5lw.png", "BeOS Deskbar"),
        ("desktailor_Y9yS1eKduS.png", "Amiga Workbench"),
        ("desktailor_MH0wQ5PPCj.png", "Mac OS X gray"),
    ]
    left, max_w, max_h = 64, w - 128, 28
    y = 178
    for name, label in rows:
        img = shot(name)
        s = min(max_w / img.width, max_h / img.height)
        tw, th = round(img.width * s), round(img.height * s)
        bar = img.resize((tw, th), Image.Resampling.LANCZOS)
        d.text((left, y), label, font=font(16, "semibold"), fill=theme["dim"])
        place(bg, bar, left, y + 25, radius=6, theme=theme, dy=6)
        y += 25 + th + 29
    bg.convert("RGB").save(os.path.join(OUT, "showcase-bars-1600x900.png"))
    print("wrote showcase-bars-1600x900.png")


def showcase_titlebars():
    w, h = 1600, 900
    theme = DARK
    bg = background(w, h, theme, "tl")
    d = ImageDraw.Draw(bg)
    d.text((64, 46), "New title bars for your programs", font=font(50, "semibold"), fill=theme["text"])
    d.text((64, 114), "Each shot is the same Notepad window with a different skin. Works on 64-bit and 32-bit programs. Or design your own.",
           font=font(21), fill=theme["dim"])
    items = [
        ("notepad_2dHXJWxtz2.png", "BeOS"),
        ("notepad_TVlxB32u1e.png", "Windows 95"),
        ("notepad_hh3xXaq7zD.png", "Windows XP"),
        ("notepad_ME42ZfrgZP.png", "GNOME"),
        ("notepad_1J0QcSrxjO.png", "Gruvbox"),
        ("notepad_2uRrFbnm2Z.png", "macOS"),
    ]
    left, gap_x, gap_y = 64, 28, 50
    cell_w = (w - left * 2 - gap_x * 2) // 3
    y = 202
    for i, (name, label) in enumerate(items):
        col = i % 3
        if col == 0 and i:
            y += row_h + gap_y
        img = scaled(name, w=cell_w)
        x = left + col * (cell_w + gap_x)
        place(bg, img, x, y, radius=10, theme=theme, dy=10)
        if col == 0:
            row_h = img.height
        d.text((x + 2, y + img.height + 13), label, font=font(19, "semibold"), fill=theme["text"])
    bg.convert("RGB").save(os.path.join(OUT, "showcase-titlebars-1600x900.png"))
    print("wrote showcase-titlebars-1600x900.png")


def showcase_windows():
    w, h = 1600, 900
    theme = DARK
    bg = background(w, h, theme, "tr")
    d = ImageDraw.Draw(bg)
    d.text((64, 44), "Settings, layout editor and title bar designer", font=font(46, "semibold"), fill=theme["text"])
    d.text((64, 108), "Change the bar, its modules, the panel layout and the title bar skins in one window. Changes apply at once.",
           font=font(20), fill=theme["dim"])
    items = [
        ("desktailor_Koq7MbY849.png", "Program options"),
        ("desktailor_Vb60auZueN.png", "Launcher panel layout"),
        ("desktailor_mIwyMWSohG.png", "Custom title bar"),
    ]
    th = 512
    imgs = [scaled(name, h=th) for name, _ in items]
    gap = 34
    total = sum(i.width for i in imgs) + gap * (len(imgs) - 1)
    x = (w - total) // 2
    y = 170
    for img, (_, label) in zip(imgs, items):
        place(bg, img, x, y, radius=12, theme=theme, dy=10)
        d.text((x + 2, y + img.height + 12), label, font=font(18, "semibold"), fill=theme["text"])
        x += img.width + gap
    # The small island capsules on one line below the windows.
    caps = [
        ("desktailor_5dlSvyoUnb.png", 0),
        ("desktailor_gIrp8UefVs.png", 0),
        ("desktailor_cWTkXHNdqX.png", 0),
        ("desktailor_3A8VulUUuG.png", 0),
        ("desktailor_DxcHo0azWA.png", 0),
    ]
    imgs = [shot(name) for name, _ in caps]
    gap = 30
    total = sum(i.width for i in imgs) + gap * (len(imgs) - 1)
    x = (w - total) // 2
    cy = 792
    for img in imgs:
        place(bg, img, x, cy, radius=img.height // 2, theme=theme, dy=8)
        x += img.width + gap
    caption = ("Dynamic island style pills: time, or music with a song position line. "
               "The second pill shows an island peek when a new song starts.")
    cap_font = font(17)
    d.text(((w - d.textlength(caption, font=cap_font)) / 2, 748), caption, font=cap_font, fill=theme["dim"])
    d.text((64, h - 52), "Also: task manager, playlist, notes and stopwatch windows, all with the same look.",
           font=font(17), fill=theme["dim"])
    bg.convert("RGB").save(os.path.join(OUT, "showcase-windows-1600x900.png"))
    print("wrote showcase-windows-1600x900.png")


INK = (244, 247, 251, 255)
ACC = (76, 141, 255, 255)
SOFT = (244, 247, 251, 165)


def module_icon(kind, size=46, ss=4):
    """Draw a module icon in the same shapes as the bar (see ui/panel.slint)."""
    n = size * ss
    img = Image.new("RGBA", (n, n), (0, 0, 0, 0))
    d = ImageDraw.Draw(img)
    u = n / 24.0

    def rr(x0, y0, x1, y1, r, fill=None, outline=None, w=0.0):
        if x1 < x0:
            x0, x1 = x1, x0
        if y1 < y0:
            y0, y1 = y1, y0
        d.rounded_rectangle([x0 * u, y0 * u, x1 * u, y1 * u], r * u, fill=fill, outline=outline,
                            width=max(1, round(w * u)) if w else 0)

    if kind == "system":
        # The gear glyph the bar draws for the Gear menu.
        f = ImageFont.truetype(os.path.join(FONT_DIR, "segmdl2.ttf"), round(n * 0.82))
        d.text((n / 2, n / 2), "\uE713", font=f, fill=INK, anchor="mm")
    elif kind == "media":
        # The note the player shows when a song has no cover art.
        f = ImageFont.truetype(os.path.join(FONT_DIR, "seguisym.ttf"), round(n * 0.95))
        d.text((n / 2, n / 2), "\u266A", font=f, fill=INK, anchor="mm")
    elif kind == "launcher":
        for x, y, c in [(3.5, 3.5, INK), (12.5, 3.5, ACC), (3.5, 12.5, ACC), (12.5, 12.5, INK)]:
            rr(x, y, x + 8, y + 8, 1.8, fill=c)
    elif kind == "tasks":
        rr(2.5, 4.5, 21.5, 19.5, 2.2, outline=INK, w=1.6)
        rr(4.6, 6.4, 19.4, 9.6, 0.8, fill=SOFT)
    elif kind == "tray":
        d.polygon([(4 * u, 13 * u), (12 * u, 5 * u), (20 * u, 13 * u)], fill=INK)
        for x in (5.0, 10.0, 15.0):
            rr(x, 16, x + 4, 20, 1.3, fill=ACC)
    elif kind == "volume":
        d.polygon([(2.5 * u, 8.5 * u), (8 * u, 8.5 * u), (14 * u, 2.5 * u),
                   (14 * u, 21.5 * u), (8 * u, 15.5 * u), (2.5 * u, 15.5 * u)], fill=INK)
        d.arc([13.5 * u, 7 * u, 22.5 * u, 17 * u], -50, 50, fill=ACC, width=round(1.6 * u))
        d.arc([13.5 * u, 3.5 * u, 26.5 * u, 20.5 * u], -45, 45, fill=ACC, width=round(1.6 * u))
    elif kind == "clock":
        c, r = 12.0, 8.8
        d.ellipse([(c - r) * u, (c - r) * u, (c + r) * u, (c + r) * u], outline=INK, width=round(1.8 * u))
        d.line([(c * u, c * u), (c * u, (c - 5.6) * u)], fill=INK, width=round(1.8 * u))
        d.line([(c * u, c * u), ((c + 4.4) * u, (c + 1.8) * u)], fill=INK, width=round(1.8 * u))
        rr(c - 1.4, c - 1.4, c + 1.4, c + 1.4, 1.4, fill=ACC)
    elif kind == "calendar":
        rr(3.5, 4.5, 20.5, 21, 2.4, outline=INK, w=1.7)
        rr(5.0, 6.0, 19.0, 9.6, 0.8, fill=ACC)
        f = ImageFont.truetype(os.path.join(FONT_DIR, "segoeuib.ttf"), round(9.0 * u))
        d.text((12 * u, 15.6 * u), "31", font=f, fill=INK, anchor="mm")
    elif kind == "weather":
        cx, cy, r = 18.0, 5.5, 2.8
        for dx, dy in [(0, -1), (0, 1), (-1, 0), (1, 0)]:
            d.line([((cx + dx * (r + 1.4)) * u, (cy + dy * (r + 1.4)) * u),
                    ((cx + dx * (r + 2.7)) * u, (cy + dy * (r + 2.7)) * u)], fill=ACC, width=round(1.5 * u))
        d.ellipse([(cx - r) * u, (cy - r) * u, (cx + r) * u, (cy + r) * u], fill=ACC)
        rr(2.5, 11.5, 21.5, 18.5, 3.5, fill=INK)
        d.ellipse([4.5 * u, 6.6 * u, 13.5 * u, 15.6 * u], fill=INK)
        d.ellipse([10.5 * u, 7.6 * u, 19.5 * u, 16.6 * u], fill=INK)
    elif kind == "monitor":
        heights = [6.5, 10.0, 5.0, 12.0, 8.0, 14.0, 9.5]
        base_y = 20.5
        for i, hgt in enumerate(heights):
            x = 2.8 + i * 2.85
            rr(x, base_y - hgt, x + 1.95, base_y, 0.5, fill=ACC if hgt == 14.0 else SOFT)
        rr(2.0, 21.2, 22.0, 22.0, 0.4, fill=(244, 247, 251, 80))
    elif kind == "notes":
        rr(4.5, 3.5, 19.5, 20.5, 2.0, outline=INK, w=1.6)
        rr(8.0, 9.5, 16.0, 11.0, 0.75, fill=INK)
        rr(8.0, 14.0, 16.0, 15.5, 0.75, fill=INK)
    elif kind == "clipboard":
        rr(4.5, 6.0, 19.5, 21.0, 2.0, outline=INK, w=1.6)
        rr(8.5, 2.5, 15.5, 8.0, 1.5, fill=INK)
        rr(8.2, 12.0, 15.8, 13.5, 0.75, fill=INK)
        rr(8.2, 15.8, 15.8, 17.3, 0.75, fill=INK)
    elif kind == "stopwatch":
        rr(9.2, 1.3, 14.8, 4.3, 1.2, fill=INK)
        c, cy, r = 12.0, 13.5, 8.4
        d.ellipse([(c - r) * u, (cy - r) * u, (c + r) * u, (cy + r) * u], outline=INK, width=round(1.8 * u))
        d.line([(c * u, cy * u), (c * u, (cy - 5.0) * u)], fill=INK, width=round(1.8 * u))
    elif kind == "keepawake":
        rr(2.5, 11.5, 17.0, 21.0, 2.4, outline=INK, w=1.6)
        d.ellipse([16.0 * u, 13.6 * u, 21.8 * u, 19.4 * u], outline=INK, width=round(1.6 * u))
        rr(6.9, 3.6, 8.4, 9.4, 0.75, fill=INK)
        rr(11.0, 2.0, 12.5, 10.0, 0.75, fill=INK)
    elif kind == "recycle":
        rr(3.0, 4.4, 21.0, 6.5, 1.0, fill=INK)
        rr(8.2, 2.3, 15.8, 4.4, 0.9, fill=INK)
        rr(5.5, 7.8, 18.5, 21.5, 2.0, outline=INK, w=1.6)
        rr(9.4, 11.0, 10.8, 18.2, 0.7, fill=INK)
        rr(13.2, 11.0, 14.6, 18.2, 0.7, fill=INK)
    return img.resize((size, size), Image.Resampling.LANCZOS)


def showcase_modules():
    w, h = 1600, 900
    theme = DARK
    bg = background(w, h, theme, "tr")
    d = ImageDraw.Draw(bg)
    d.text((64, 44), "A module for every job", font=font(50, "semibold"), fill=theme["text"])
    d.text((64, 110), "Pick the modules you want and drag them to any place on the bar. Each one has its own settings page and right-click menu.",
           font=font(20), fill=theme["dim"])
    cards = [
        ("launcher", "Launcher", "Start menu with search, pinned apps and recent files."),
        ("tasks", "Tasks", "Buttons for open windows, with previews on hover."),
        ("tray", "Tray", "System tray icons. Hidden icons sit behind a chevron."),
        ("system", "Gear menu", "Quick actions: Wi-Fi, Bluetooth, dark mode, layouts, volume and power."),
        ("media", "Media", "Music player, playlist and song progress, or the Windows media session."),
        ("volume", "Volume", "Volume slider, sound output picker, app mixer and on-screen display."),
        ("clock", "Clock", "Time in 12 or 24 hour format, with world clocks."),
        ("calendar", "Date", "Today's date. Click it to open the month calendar."),
        ("weather", "Weather", "Current conditions, forecast and severe weather alerts."),
        ("monitor", "System monitor", "CPU, memory, disk, network and GPU graphs, plus battery."),
        ("notes", "Notes", "A notes window on the bar for quick text."),
        ("clipboard", "Clipboard", "History of copied text, with pinned items."),
        ("stopwatch", "Stopwatch", "Stopwatch, timer and alarm."),
        ("keepawake", "Keep Awake", "Keeps the screen and the PC awake."),
        ("recycle", "Recycle bin", "Shows when the bin has files, and empties it."),
    ]
    cols, gap_x, gap_y, card_h = 5, 22, 20, 176
    card_w = (w - 128 - gap_x * (cols - 1)) // cols
    total = card_w * cols + gap_x * (cols - 1)
    x0 = 64 + (w - 128 - total) // 2
    y0 = 190
    for i, (kind, name, text) in enumerate(cards):
        col, row = i % cols, i // cols
        x = x0 + col * (card_w + gap_x)
        y = y0 + row * (card_h + gap_y)
        d.rounded_rectangle([x, y, x + card_w - 1, y + card_h - 1], 16, fill=(18, 28, 45), outline=(48, 74, 120), width=1)
        tx, ty = x + 18, y + 18
        d.rounded_rectangle([tx, ty, tx + 46, ty + 46], 11, fill=(28, 46, 78), outline=(66, 112, 190), width=1)
        comp(bg, module_icon(kind), tx, ty)
        d.text((tx + 46 + 14, ty + 23), name, font=font(20, "semibold"), fill=theme["text"], anchor="lm")
        paragraph(d, (x + 18, y + 82), text, font(17), theme["dim"], card_w - 36, 6)
    d.text((64, 786), "Also: focused window title, wallpaper, virtual desktops, keyboard layout, Show Desktop and a virtual pet.",
           font=font(18), fill=theme["dim"])
    d.text((64, h - 52), REPO_URL, font=font(17), fill=theme["dim"])
    bg.convert("RGB").save(os.path.join(OUT, "showcase-modules-1600x900.png"))
    print("wrote showcase-modules-1600x900.png")


def post_wide():
    w, h = 1600, 900
    theme = DARK
    bg = background(w, h, theme, "tr")
    d = ImageDraw.Draw(bg)
    d.text((64, 56), "Give your Windows desktop a new look.", font=font(58, "semibold"), fill=theme["text"])
    paragraph(d, (64, 138),
              "A desktop bar and title bar skins for your programs. 30+ built-in layouts, or make your own: "
              "full-length bars, docks or island pills. Put bars on any side, up to four per monitor, "
              "with multi-monitor support.",
              font(22), theme["dim"], w - 128, 8)
    gap = 32
    card_w = (w - 128 - gap) // 2
    y = 244
    for i, (name, label) in enumerate([
        ("6AVRjjFv2V.png", "Dark layout"),
        ("iVtrmfVgMx.png", "Light layout"),
    ]):
        img = desktop(name, w=card_w)
        x = 64 + i * (card_w + gap)
        place(bg, img, x, y, radius=14, theme=theme)
        d.text((x + 4, y + img.height + 14), label, font=font(19, "semibold"), fill=theme["dim"])
    chips(d, (64, 760), ["30+ layouts, or your own", "Bars, docks or islands", "Any side, up to 4 per monitor", "Multi-monitor", "Title bar skins", "Music player"], font(19, "semibold"), theme)
    d.text((64, h - 52), REPO_URL, font=font(17), fill=theme["dim"])
    bg.convert("RGB").save(os.path.join(OUT, "post-wide-1600x900.png"))
    print("wrote post-wide-1600x900.png")


def post_square():
    w, h = 1080, 1080
    theme = DARK
    bg = background(w, h, theme, "tr")
    d = ImageDraw.Draw(bg)
    brand(d, 64, 56, theme, 66, 58)
    d.text((64, 148), "A configurable desktop bar for Windows 10 and 11.", font=font(26), fill=theme["dim"])
    pic = desktop("iVtrmfVgMx.png", w=w - 128)
    px = 64
    py = 214
    place(bg, pic, px, py, radius=14, theme=theme)
    y = py + pic.height + 30
    y = chips(d, (64, y), ["30+ layouts, or your own", "Full bars, docks, islands", "Any side, 4 per monitor", "Multi-monitor"], font(18, "semibold"), theme, pad_x=16)
    # A row of title bar skins fills the bottom of the card.
    row = ["notepad_2dHXJWxtz2.png", "notepad_hh3xXaq7zD.png", "notepad_2uRrFbnm2Z.png"]
    gap, n = 32, len(row)
    thumb_w = (w - 128 - gap * (n - 1)) // n
    ty = y + 34
    for i, name in enumerate(row):
        img = scaled(name, w=thumb_w)
        place(bg, img, 64 + i * (thumb_w + gap), ty, radius=8, theme=theme, dy=8)
    d.text((64, h - 52), "Title bars for other programs, a layout editor and a built-in music player.", font=font(18), fill=theme["dim"])
    d.text((w - 64 - int(d.textlength(REPO_URL, font=font(18))), h - 52), REPO_URL, font=font(18), fill=theme["dim"])
    bg.convert("RGB").save(os.path.join(OUT, "post-square-1080x1080.png"))
    print("wrote post-square-1080x1080.png")


if __name__ == "__main__":
    os.makedirs(OUT, exist_ok=True)
    social(DARK, "iVtrmfVgMx.png", "github-social-dark-1200x630.png")
    social(LIGHT, "6AVRjjFv2V.png", "github-social-light-1200x630.png")
    readme_hero(DARK, "iVtrmfVgMx.png", "github-readme-hero-1280x640.png")
    readme_hero(LIGHT, "6AVRjjFv2V.png", "github-readme-hero-light-1280x640.png")
    showcase_bars()
    showcase_titlebars()
    showcase_windows()
    showcase_modules()
    post_wide()
    post_square()
