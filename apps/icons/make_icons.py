#!/usr/bin/env python3
"""Cosmos Studio icon set, One UI 9 style (original artwork, no third-party logos).

One source of truth per app: a white monochrome glyph on a 24-unit grid (content ~3..21), drawn as
SVG path data that is also valid Android pathData, so the same shapes feed:
  * svg/<app>.svg + svg/<app>-small.svg   (the editable sources; -small = simplified glyph for 16-24 px)
  * out/png/<app>/<size>.png               (16 20 24 32 40 48 64 96 128 256, rendered by rsvg-convert)
  * out/<app>.ico                          (multi-size; BMP frames below 96 px, PNG frames from 96 px up)
  * out/android/<app>/res/...              (adaptive launcher icon: gradient background + vector glyph,
                                             monochrome layer for themed icons, PNG fallbacks per density)
  * out/preview.png                        (every icon at 256 and 24 px on black)

Icon shape: superellipse squircle (n = 5) filling ~92 % of the canvas (snapped to whole pixels at small
sizes so the edge stays crisp), a vertical light->dark overlay (about +-8 %), a soft inner top highlight
(32 px and up) and a very soft drop shadow (48 px and up).

Usage: python3 make_icons.py            (writes everything under this folder)
"""
import io
import math
import os
import struct
import subprocess
import sys

from PIL import Image, ImageDraw, ImageFont

HERE = os.path.dirname(os.path.abspath(__file__))
SVG_DIR = os.path.join(HERE, "svg")
OUT = os.path.join(HERE, "out")
SIZES = [16, 20, 24, 32, 40, 48, 64, 96, 128, 256]
SMALL_MAX = 24            # sizes up to this use the simplified glyph
SQUIRCLE_N = 5.0
FILL = 0.92               # squircle extent / canvas

# ---------------------------------------------------------------------------------------------
# Path helpers (absolute commands only: M L H V A C Q Z, accepted by SVG and Android pathData)
# ---------------------------------------------------------------------------------------------

def f(v):
    s = f"{v:.3f}".rstrip("0").rstrip(".")
    return "0" if s in ("-0", "") else s


def pt(x, y):
    return f"{f(x)},{f(y)}"


def circle(cx, cy, r):
    return (f"M{pt(cx - r, cy)} A{f(r)},{f(r)} 0 1 0 {pt(cx + r, cy)} "
            f"A{f(r)},{f(r)} 0 1 0 {pt(cx - r, cy)} Z")


def rrect(x0, y0, x1, y1, r):
    return (f"M{pt(x0 + r, y0)} H{f(x1 - r)} A{f(r)},{f(r)} 0 0 1 {pt(x1, y0 + r)} V{f(y1 - r)} "
            f"A{f(r)},{f(r)} 0 0 1 {pt(x1 - r, y1)} H{f(x0 + r)} A{f(r)},{f(r)} 0 0 1 {pt(x0, y1 - r)} "
            f"V{f(y0 + r)} A{f(r)},{f(r)} 0 0 1 {pt(x0 + r, y0)} Z")


def polar(cx, cy, r, deg):
    a = math.radians(deg)
    return cx + r * math.cos(a), cy - r * math.sin(a)   # maths angle, y pointing down


def arc(cx, cy, r, a0, a1):
    """Arc from maths angle a0 to a1 (degrees); a1 < a0 runs clockwise on screen."""
    x0, y0 = polar(cx, cy, r, a0)
    x1, y1 = polar(cx, cy, r, a1)
    large = 1 if abs(a1 - a0) > 180 else 0
    sweep = 1 if a1 < a0 else 0
    return f"M{pt(x0, y0)} A{f(r)},{f(r)} 0 {large} {sweep} {pt(x1, y1)}"


def poly(points, close=True):
    d = "M" + " L".join(pt(x, y) for x, y in points)
    return d + (" Z" if close else "")


def ellipse(cx, cy, rx, ry, rot):
    """Ellipse with semi-axis rx along maths angle `rot`."""
    p1 = polar(cx, cy, rx, rot)
    p2 = polar(cx, cy, rx, rot + 180)
    # SVG's x-axis-rotation is clockwise on screen, maths angles are counter-clockwise.
    return (f"M{pt(*p1)} A{f(rx)},{f(ry)} {f(-rot)} 1 0 {pt(*p2)} "
            f"A{f(rx)},{f(ry)} {f(-rot)} 1 0 {pt(*p1)} Z")


def sparkle(cx, cy, R, k=0.16):
    """Four-point star with concave sides."""
    c = R * k
    return (f"M{pt(cx, cy - R)} Q{pt(cx + c, cy - c)} {pt(cx + R, cy)} Q{pt(cx + c, cy + c)} {pt(cx, cy + R)} "
            f"Q{pt(cx - c, cy + c)} {pt(cx - R, cy)} Q{pt(cx - c, cy - c)} {pt(cx, cy - R)} Z")


def diamond(cx, cy, h):
    return poly([(cx, cy - h), (cx + h, cy), (cx, cy + h), (cx - h, cy)])


def S(d, w=None):            # stroked outline (width w, defaults to the variant's stroke)
    return {"d": d, "kind": "stroke", "w": w}


def F(d, evenodd=False):     # filled shape
    return {"d": d, "kind": "fill", "evenodd": evenodd}


def FS(d, w=1.4):            # filled shape whose corners are rounded by a same-colour stroke
    return {"d": d, "kind": "fillstroke", "w": w}

# ---------------------------------------------------------------------------------------------
# Glyphs. g(small) -> list of elements. 24-unit grid, centre (12, 12).
# ---------------------------------------------------------------------------------------------

def g_gallery(small):
    if small:   # four round petals
        return [F(" ".join(circle(*polar(12, 12, 4.4, 45 + 90 * i), 3.7) for i in range(4)))]
    petals = [S(ellipse(*polar(12, 12, 6.0, 90 + 60 * i), 2.85, 2.0, 90 + 60 * i)) for i in range(6)]
    return petals + [F(circle(12, 12, 1.35))]


def g_photo(small):
    if small:
        return [S(rrect(3, 4.5, 21, 19.5, 3.2)),
                F(poly([(6.5, 16.5), (10.3, 11.4), (13, 14.6), (14.8, 12.6), (17.5, 16.5)])),
                F(circle(15.6, 8.6, 1.6))]
    frame = (f"M{pt(11.5, 17)} H5.5 A2.5,2.5 0 0 1 3,14.5 V6.5 A2.5,2.5 0 0 1 5.5,4 H14.5 "
             f"A2.5,2.5 0 0 1 17,6.5 V10.5")
    # pencil along the 45 degree diagonal into the frame's open corner
    p0, p1, n, dlen = (20.4, 12.6), (15.9, 17.1), 1.15, 2.1
    tip = (p1[0] - dlen * 0.7071, p1[1] + dlen * 0.7071)
    pencil = poly([(p0[0] + n, p0[1] + n), (p1[0] + n, p1[1] + n), tip, (p1[0] - n, p1[1] - n),
                   (p0[0] - n, p0[1] - n)])
    return [S(frame), S(poly([(6, 14), (8.8, 10.6), (11.3, 13.2)], close=False)), F(circle(12.6, 7.9, 1.35)),
            S(pencil)]


def g_video(small):
    tri = poly([(10, 8.6), (15.6, 12), (10, 15.4)])
    return [S(rrect(3, 4.5, 21, 19.5, 4 if not small else 3.4)), FS(tri, 1.6 if not small else 1.2)]


def g_motion(small):
    # motion path from a small start keyframe to a big end keyframe
    if small:
        return [S(f"M{pt(5, 19)} C{pt(6.4, 13.2)} {pt(9.6, 9.6)} {pt(13.2, 8.4)}"), FS(diamond(17, 7, 3.6), 1.2)]
    return [S(f"M{pt(7, 16.2)} C{pt(8.4, 12.2)} {pt(10.6, 9.6)} {pt(13.2, 8.4)}"),
            FS(diamond(17, 7, 3.4), 1.3), S(diamond(5.4, 18.6, 2.1), 1.6)]


def g_files(small):
    body = ("M3,7.4 A2.2,2.2 0 0 1 5.2,5.2 H9.4 L11.6,7.4 H18.8 A2.2,2.2 0 0 1 21,9.6 V16.8 "
            "A2.2,2.2 0 0 1 18.8,19 H5.2 A2.2,2.2 0 0 1 3,16.8 Z")
    if small:
        return [FS(body, 1.0)]
    return [S(body), S("M3,10.6 H21")]


def g_mail(small):
    return [S(rrect(3, 5.5, 21, 18.5, 2.8)), S(poly([(3.8, 7.4), (12, 13), (20.2, 7.4)], close=False))]


def g_chat(small):
    bubble = ("M7.8,4 H16.2 A4.8,4.8 0 0 1 21,8.8 V11.7 A4.8,4.8 0 0 1 16.2,16.5 H12 L7.4,20 V16.3 "
              "A4.8,4.8 0 0 1 3,11.7 V8.8 A4.8,4.8 0 0 1 7.8,4 Z")
    if small:
        return [S(bubble)]
    return [S(bubble)] + [F(circle(x, 10.25, 1.15)) for x in (8, 12, 16)]


def g_messenger(small):
    # Cosmos Messenger (WhatsApp Web shell): a rounded speech bubble with its tail on the right and two
    # lines of text. Deliberately unlike WhatsApp's mark (round bubble, tail bottom-left, handset) and
    # unlike Cosmos Chat's bubble (tail left, three dots).
    bubble = ("M7.8,4 H16.2 A4.8,4.8 0 0 1 21,8.8 V11.7 A4.8,4.8 0 0 1 16.8,16.46 V20 L12.4,16.5 H7.8 "
              "A4.8,4.8 0 0 1 3,11.7 V8.8 A4.8,4.8 0 0 1 7.8,4 Z")
    if small:
        return [S(bubble)]
    return [S(bubble), S("M7.7,8.9 H16.3"), S("M7.7,12.2 H13.1")]


def g_settings(small):
    teeth, ro, ri = 8, 9.0, 6.7
    pts = []
    for i in range(teeth):
        a = 90 + i * 360 / teeth
        for da, r in ((-15, ri), (-8.5, ro), (8.5, ro), (15, ri)):
            pts.append(polar(12, 12, r, a + da))
    return [S(poly(pts)), S(circle(12, 12, 2.9 if not small else 2.6))]


def g_tasks(small):
    return [S(arc(12, 13.4, 8.5, 210, -30)), S(f"M12,13.4 L{pt(*polar(12, 13.4, 5.6, 52))}"),
            F(circle(12, 13.4, 1.9 if not small else 2.1))]


def g_desktop(small):
    boxes = [(3.5, 3.5), (13.5, 3.5), (3.5, 13.5), (13.5, 13.5)]
    if small:
        return [F(" ".join(rrect(x - 0.4, y - 0.4, x + 7.4, y + 7.4, 2.2) for x, y in boxes))]
    return [S(rrect(x, y, x + 7, y + 7, 2.1)) for x, y in boxes]


def g_taskbar(small):
    out = [S(rrect(3, 4, 21, 17, 2.8)), S("M9,20.5 H15")]
    if small:
        return out[:1] + [F(rrect(6.5, 11.6, 17.5, 14.2, 1.3))]
    return out + [F(rrect(6.5, 12.2, 17.5, 14.4, 1.1))]


def g_display(small):
    return [S(rrect(3.6, 6, 13.8, 14.6, 1.7)), S("M2.6,17.8 H14.8"), S(rrect(16.2, 4.6, 21.6, 18.8, 2))]


def g_select(small):
    a, b, L, r = 3.5, 20.5, 5.0, 2.4
    brackets = [
        f"M{pt(a, a + L)} V{f(a + r)} A{f(r)},{f(r)} 0 0 1 {pt(a + r, a)} H{f(a + L)}",
        f"M{pt(b - L, a)} H{f(b - r)} A{f(r)},{f(r)} 0 0 1 {pt(b, a + r)} V{f(a + L)}",
        f"M{pt(b, b - L)} V{f(b - r)} A{f(r)},{f(r)} 0 0 1 {pt(b - r, b)} H{f(b - L)}",
        f"M{pt(a + L, b)} H{f(a + r)} A{f(r)},{f(r)} 0 0 1 {pt(a, b - r)} V{f(b - L)}",
    ]
    return [S(d) for d in brackets] + [F(sparkle(12, 12, 5.2 if not small else 5.6))]


def g_index(small):
    return [S(circle(10.4, 10.4, 6.6)), S("M15.3,15.3 L20.2,20.2"),
            F(sparkle(10.4, 10.4, 3.6 if not small else 3.4))]


def g_share(small):
    r = 7.8
    out = [S(arc(12, 12, r, 28, 172)), S(arc(12, 12, r, 208, 352))]
    # arrowheads at the arc ends (left end of the top arc points down, right end of the bottom arc up)
    for (ex, ey), dy in ((polar(12, 12, r, 172), 1), (polar(12, 12, r, 352), -1)):
        h = 2.6
        out.append(S(poly([(ex - h, ey - dy * h * 0.35), (ex, ey + dy * h * 0.75), (ex + h, ey - dy * h * 0.35)],
                          close=False)))
    if not small:
        out.append(F(circle(12, 12, 2.0)))
    else:
        out.append(F(circle(12, 12, 2.2)))
    return out


def g_record(small):
    return [S(rrect(3, 4, 21, 17, 3)), F(circle(12, 10.5, 3.1 if not small else 3.3)), S("M9,20.5 H15")]


def g_recording(small):  # tray state while recording
    return [S(circle(12, 12, 8.4)), F(circle(12, 12, 4.6))]


def g_play(small):
    body = ("M7.4,6.8 H16.6 A5,5 0 0 1 21.5,10.8 L22.3,15.4 A2.9,2.9 0 0 1 17.3,17.9 L15.3,15.6 H8.7 "
            "L6.7,17.9 A2.9,2.9 0 0 1 1.7,15.4 L2.5,10.8 A5,5 0 0 1 7.4,6.8 Z")
    plus = [S("M5.6,11.4 H9.6"), S("M7.6,9.4 V13.4")]
    if small:
        return [S(body)] + plus
    return [S(body)] + plus + [F(circle(16.2, 10.3, 1.05)), F(circle(18.0, 12.5, 1.05))]


def g_update(small):
    return [S(circle(12, 12, 8.6)), S("M12,7.4 V15.6"), S(poly([(8.6, 12.4), (12, 15.8), (15.4, 12.4)], close=False))]


def g_link(small):
    out = [S(rrect(3, 4.5, 9.6, 19.5, 2)), S(rrect(12.2, 7, 21, 14.6, 1.5)), S("M11.2,17.8 H22")]
    if not small:
        out.append(F(circle(6.3, 16.6, 0.9)))
    return out


def g_relay(small):
    out = [S(rrect(2.8, 4, 14, 10.4, 1.8)), S(rrect(2.8, 13.6, 14, 20, 1.8)),
           S("M18.4,20 V4.8"), S(poly([(15.6, 7.6), (18.4, 4.8), (21.2, 7.6)], close=False))]
    if not small:
        out += [F(circle(6, 7.2, 0.95)), F(circle(6, 16.8, 0.95))]
    return out


def g_lock(small):
    # Cosmos Lock: a padlock (shackle + rounded body + keyhole)
    shackle = "M8.2,10.6 V8.2 A3.8,3.8 0 0 1 15.8,8.2 V10.6"
    if small:
        return [S(shackle), FS(rrect(5, 10.6, 19, 20.4, 2.6), 1.0)]
    return [S(shackle), S(rrect(5, 10.6, 19, 20.4, 3)), F(circle(12, 14.9, 1.45)), S("M12,15.6 V17.6", 1.6)]


def g_notes(small):
    # a page with lines, and a pen writing on it
    page = "M13.4,20.6 H7 Q4.6,20.6 4.6,18.2 V5.8 Q4.6,3.4 7,3.4 H15 Q17.4,3.4 17.4,5.8 V8.2"
    pen = poly([(12.5, 17.3), (18.6, 11.2), (20.9, 13.5), (14.8, 19.6), (11.9, 20.2)])
    if small:
        return [S(page), FS(pen, 1.0), S("M8.4,8.4 H13.4")]
    return [S(page), FS(pen, 1.1), S("M8.2,8 H13.8", 1.6), S("M8.2,11.8 H12.4", 1.6)]


def g_trade(small):
    # two candles of a price chart, and the line going up over them
    if small:
        return [F(rrect(4.4, 12.6, 8.6, 20.6, 1.2)), F(rrect(12.2, 9.6, 16.4, 17.6, 1.2)), S("M4.4,8.4 L10.2,4.6"), S("M18.8,3.6 V13")]
    return [S("M6.4,11 V20.8", 1.6), F(rrect(4.2, 13, 8.6, 18.6, 1.2)), S("M12,8.4 V18.4", 1.6), F(rrect(9.8, 10.4, 14.2, 16, 1.2)),
            S("M17.6,3.4 V14.4", 1.6), F(rrect(15.4, 5.4, 19.8, 11.6, 1.2))]


AI = ("#7C5CFF", "#3E91FF")   # Cosmos AI gradient (top-left -> bottom-right)
APPS = [
    # key, display name, colour (or gradient), glyph
    ("gallery", "Gallery", "#F2596E", g_gallery),
    ("photo", "Photo", "#FF7A45", g_photo),
    ("video", "Video", "#8C6CFF", g_video),
    ("motion", "Motion", "#6C5CE7", g_motion),
    ("files", "Files", "#FFB33E", g_files),
    ("mail", "Mail", "#FF5A4E", g_mail),
    ("chat", "Chat", "#3E91FF", g_chat),
    ("messenger", "Messenger", "#3DDC84", g_messenger),
    ("settings", "Settings", "#7E8A9A", g_settings),
    ("tasks", "Tasks", "#1FB59A", g_tasks),
    ("desktop", "Desktop", "#4C7DFF", g_desktop),
    ("taskbar", "Taskbar", "#2F6BFF", g_taskbar),
    ("display", "Display", "#3E91FF", g_display),
    ("select", "Select", AI, g_select),
    ("index", "Index", AI, g_index),
    ("share", "Share", "#1FA8FF", g_share),
    ("record", "Record", "#FF4D4D", g_record),
    ("recording", "Recording", "#FF3838", g_recording),
    ("play", "Play", "#B45CFF", g_play),
    ("update", "Update", "#3DDC84", g_update),
    ("link", "Link", "#1FA8FF", g_link),
    ("relay", "Relay", "#14B8A6", g_relay),
    ("lock", "Lock", "#3E91FF", g_lock),
    ("notes", "Notes", ("#FF9A3D", "#FF5470"), g_notes),
    ("trade", "Trade", ("#19C3B2", "#2F6BFF"), g_trade),
]

# ---------------------------------------------------------------------------------------------
# SVG assembly
# ---------------------------------------------------------------------------------------------

def squircle_path(cx, cy, a, n=SQUIRCLE_N, steps=192):
    pts = []
    for i in range(steps):
        t = 2 * math.pi * i / steps
        c, s = math.cos(t), math.sin(t)
        x = a * math.copysign(abs(c) ** (2 / n), c)
        y = a * math.copysign(abs(s) ** (2 / n), s)
        pts.append((cx + x, cy + y))
    return "M" + " L".join(f"{x:.3f},{y:.3f}" for x, y in pts) + " Z"


def half_extent(size):
    if size <= 64:   # whole-pixel edges at small sizes
        return round(FILL * size / 2)
    return FILL * size / 2


def stroke_width(size, small):
    if not small:
        return 1.9
    return {16: 2.7, 20: 2.5, 24: 2.4}.get(size, 2.4)


def glyph_scale(size, small):
    # content spans ~18 grid units; ~50 % of the canvas normally, ~60 % when simplified (16-24 px)
    return (0.60 if small else 0.50) * size / 18.0


def glyph_svg(elements, sw, colour="#FFFFFF"):
    out = []
    for e in elements:
        if e["kind"] == "stroke":
            w = e["w"] or sw
            out.append(f'<path d="{e["d"]}" fill="none" stroke="{colour}" stroke-width="{f(w)}" '
                       f'stroke-linecap="round" stroke-linejoin="round"/>')
        elif e["kind"] == "fill":
            rule = ' fill-rule="evenodd"' if e.get("evenodd") else ""
            out.append(f'<path d="{e["d"]}" fill="{colour}"{rule}/>')
        else:
            out.append(f'<path d="{e["d"]}" fill="{colour}" stroke="{colour}" stroke-width="{f(e["w"])}" '
                       f'stroke-linejoin="round"/>')
    return "\n    ".join(out)


def base_fill_defs(colour):
    if isinstance(colour, tuple):
        return (f'<linearGradient id="base" x1="0" y1="0" x2="1" y2="1">'
                f'<stop offset="0" stop-color="{colour[0]}"/><stop offset="1" stop-color="{colour[1]}"/>'
                f'</linearGradient>'), "url(#base)"
    return "", colour


def icon_svg(key, colour, glyph, size, small=None):
    if small is None:
        small = size <= SMALL_MAX
    c = size / 2
    a = half_extent(size)
    sq = squircle_path(c, c, a)
    base_def, base_fill = base_fill_defs(colour)
    k = glyph_scale(size, small)
    sw = stroke_width(size, small)
    parts = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{size}" height="{size}" viewBox="0 0 {size} {size}">',
             "<defs>", base_def,
             '<linearGradient id="shade" x1="0" y1="0" x2="0" y2="1">'
             '<stop offset="0" stop-color="#FFFFFF" stop-opacity="0.15"/>'
             '<stop offset="0.5" stop-color="#FFFFFF" stop-opacity="0"/>'
             '<stop offset="0.5" stop-color="#000000" stop-opacity="0"/>'
             '<stop offset="1" stop-color="#000000" stop-opacity="0.16"/></linearGradient>',
             '<linearGradient id="hl" x1="0" y1="0" x2="0" y2="1">'
             '<stop offset="0" stop-color="#FFFFFF" stop-opacity="0.42"/>'
             '<stop offset="0.38" stop-color="#FFFFFF" stop-opacity="0"/></linearGradient>',
             f'<clipPath id="clip"><path d="{sq}"/></clipPath>']
    if size >= 48:
        sd = size * 0.012
        parts.append(f'<filter id="shadow" x="-10%" y="-10%" width="120%" height="125%">'
                     f'<feGaussianBlur stdDeviation="{sd:.2f}"/></filter>')
    parts.append("</defs>")
    if size >= 48:
        parts.append(f'<path d="{sq}" fill="#000000" fill-opacity="0.38" filter="url(#shadow)" '
                     f'transform="translate(0 {size * 0.012:.2f})"/>')
    parts.append(f'<path d="{sq}" fill="{base_fill}"/>')
    parts.append(f'<path d="{sq}" fill="url(#shade)"/>')
    if size >= 32:
        hw = max(1.0, size * 0.014)
        parts.append(f'<path d="{sq}" fill="none" stroke="url(#hl)" stroke-width="{2 * hw:.2f}" clip-path="url(#clip)"/>')
    parts.append(f'<g transform="translate({c} {c}) scale({k:.5f}) translate(-12 -12)">\n    '
                 f'{glyph_svg(glyph(small), sw)}\n</g>')
    parts.append("</svg>")
    return "\n".join(p for p in parts if p)


def render(svg_text, size):
    p = subprocess.run(["rsvg-convert", "-w", str(size), "-h", str(size), "-f", "png"],
                       input=svg_text.encode(), capture_output=True, check=True)
    return Image.open(io.BytesIO(p.stdout)).convert("RGBA")

# ---------------------------------------------------------------------------------------------
# ICO packing
# ---------------------------------------------------------------------------------------------

def bmp_frame(img):
    w, h = img.size
    px = img.tobytes("raw", "BGRA")
    rows = [px[y * w * 4:(y + 1) * w * 4] for y in range(h)]
    mask_row = ((w + 31) // 32) * 4
    hdr = struct.pack("<IiiHHIIiiII", 40, w, h * 2, 1, 32, 0, 0, 0, 0, 0, 0)
    return hdr + b"".join(reversed(rows)) + bytes(mask_row * h)


def png_frame(img):
    b = io.BytesIO()
    img.save(b, "PNG", optimize=True)
    return b.getvalue()


def write_ico(path, images):
    frames = []
    for img in images:
        data = png_frame(img) if img.size[0] >= 96 else bmp_frame(img)
        frames.append((img.size[0], data))
    out = bytearray(struct.pack("<HHH", 0, 1, len(frames)))
    off = 6 + 16 * len(frames)
    for sz, data in frames:
        d = 0 if sz >= 256 else sz
        out += struct.pack("<BBBBHHII", d, d, 0, 0, 1, 32, len(data), off)
        off += len(data)
    for _, data in frames:
        out += data
    with open(path, "wb") as fh:
        fh.write(out)

# ---------------------------------------------------------------------------------------------
# Android adaptive icon
# ---------------------------------------------------------------------------------------------

def android_colour(c, alpha="FF"):
    return "#" + alpha + c.lstrip("#").upper()


def android_fg(elements, colour="#FFFFFFFF"):
    paths = []
    for e in elements:
        if e["kind"] == "stroke":
            paths.append(f'        <path android:pathData="{e["d"]}" android:strokeColor="{colour}" '
                         f'android:strokeWidth="{f(e["w"] or 1.9)}" android:strokeLineCap="round" '
                         f'android:strokeLineJoin="round"/>')
        elif e["kind"] == "fill":
            ft = ' android:fillType="evenOdd"' if e.get("evenodd") else ""
            paths.append(f'        <path android:pathData="{e["d"]}" android:fillColor="{colour}"{ft}/>')
        else:
            paths.append(f'        <path android:pathData="{e["d"]}" android:fillColor="{colour}" '
                         f'android:strokeColor="{colour}" android:strokeWidth="{f(e["w"])}" '
                         f'android:strokeLineJoin="round"/>')
    # 108 dp canvas; the visible mask is ~72 dp, so 2 dp per grid unit makes the glyph ~50 % of it.
    return ('<?xml version="1.0" encoding="utf-8"?>\n'
            '<!-- Generated by apps/icons/make_icons.py: edit the glyph there. -->\n'
            '<vector xmlns:android="http://schemas.android.com/apk/res/android"\n'
            '    android:width="108dp" android:height="108dp" android:viewportWidth="108" android:viewportHeight="108">\n'
            '    <group android:translateX="30" android:translateY="30" android:scaleX="2" android:scaleY="2">\n'
            + "\n".join(paths) + "\n    </group>\n</vector>\n")


def android_bg(colour):
    if isinstance(colour, tuple):
        base = (f'<gradient android:type="linear" android:startX="0" android:startY="0" android:endX="108" '
                f'android:endY="108" android:startColor="{android_colour(colour[0])}" '
                f'android:endColor="{android_colour(colour[1])}"/>')
        base_attr = f'<aapt:attr name="android:fillColor">{base}</aapt:attr>'
        base_path = f'    <path android:pathData="M0,0 H108 V108 H0 Z">{base_attr}</path>\n'
    else:
        base_path = f'    <path android:pathData="M0,0 H108 V108 H0 Z" android:fillColor="{android_colour(colour)}"/>\n'
    shade = ('<aapt:attr name="android:fillColor"><gradient android:type="linear" android:startX="0" '
             'android:startY="18" android:endX="0" android:endY="90">'
             '<item android:offset="0" android:color="#26FFFFFF"/>'
             '<item android:offset="0.5" android:color="#00FFFFFF"/>'
             '<item android:offset="0.5" android:color="#00000000"/>'
             '<item android:offset="1" android:color="#29000000"/></gradient></aapt:attr>')
    return ('<?xml version="1.0" encoding="utf-8"?>\n'
            '<!-- Generated by apps/icons/make_icons.py. -->\n'
            '<vector xmlns:android="http://schemas.android.com/apk/res/android"\n'
            '    xmlns:aapt="http://schemas.android.com/aapt"\n'
            '    android:width="108dp" android:height="108dp" android:viewportWidth="108" android:viewportHeight="108">\n'
            + base_path +
            f'    <path android:pathData="M0,0 H108 V108 H0 Z">{shade}</path>\n</vector>\n')


ADAPTIVE = ('<?xml version="1.0" encoding="utf-8"?>\n'
            '<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">\n'
            '    <background android:drawable="@drawable/ic_launcher_bg" />\n'
            '    <foreground android:drawable="@drawable/ic_launcher_fg" />\n'
            '{mono}'
            '</adaptive-icon>\n')
MONO = '    <monochrome android:drawable="@drawable/ic_launcher_fg" />\n'
DENSITIES = {"mdpi": 48, "hdpi": 72, "xhdpi": 96, "xxhdpi": 144, "xxxhdpi": 192}

# ---------------------------------------------------------------------------------------------


def main():
    os.makedirs(SVG_DIR, exist_ok=True)
    os.makedirs(os.path.join(OUT, "png"), exist_ok=True)
    only = set(sys.argv[1:])
    for key, name, colour, glyph in APPS:
        if only and key not in only:
            continue
        with open(os.path.join(SVG_DIR, f"{key}.svg"), "w") as fh:
            fh.write(icon_svg(key, colour, glyph, 256, small=False))
        with open(os.path.join(SVG_DIR, f"{key}-small.svg"), "w") as fh:
            fh.write(icon_svg(key, colour, glyph, 24, small=True))
        pdir = os.path.join(OUT, "png", key)
        os.makedirs(pdir, exist_ok=True)
        imgs = []
        for s in SIZES:
            img = render(icon_svg(key, colour, glyph, s), s)
            img.save(os.path.join(pdir, f"{s}.png"))
            imgs.append(img)
        write_ico(os.path.join(OUT, f"{key}.ico"), imgs)
        # Android: adaptive icon (v26), + monochrome layer (v33), + PNG fallbacks per density
        ad = os.path.join(OUT, "android", key, "res")
        for sub in ("drawable", "mipmap-anydpi-v26", "mipmap-anydpi-v33"):
            os.makedirs(os.path.join(ad, sub), exist_ok=True)
        with open(os.path.join(ad, "drawable", "ic_launcher_fg.xml"), "w") as fh:
            fh.write(android_fg(glyph(False)))
        with open(os.path.join(ad, "drawable", "ic_launcher_bg.xml"), "w") as fh:
            fh.write(android_bg(colour))
        with open(os.path.join(ad, "mipmap-anydpi-v26", "ic_launcher.xml"), "w") as fh:
            fh.write(ADAPTIVE.format(mono=""))
        with open(os.path.join(ad, "mipmap-anydpi-v33", "ic_launcher.xml"), "w") as fh:
            fh.write(ADAPTIVE.format(mono=MONO))
        for dens, px in DENSITIES.items():
            os.makedirs(os.path.join(ad, f"mipmap-{dens}"), exist_ok=True)
            render(icon_svg(key, colour, glyph, px), px).save(os.path.join(ad, f"mipmap-{dens}", "ic_launcher.png"),
                                                                optimize=True)
        print("ok", key)
    taskbar_identity()
    preview()


def taskbar_identity():
    """Logos for Cosmos Taskbar's sparse-package identity (apps/taskbar/identity/Assets), handed over as files."""
    key, _, colour, glyph = next(a for a in APPS if a[0] == "taskbar")
    d = os.path.join(OUT, "taskbar-identity")
    os.makedirs(d, exist_ok=True)
    for name, px in (("Square44x44Logo", 44), ("StoreLogo", 50), ("Square150x150Logo", 150)):
        render(icon_svg(key, colour, glyph, px), px).save(os.path.join(d, f"{name}.png"), optimize=True)


def preview():
    cell_w, big, small = 300, 256, 24
    cols = 7
    keys = [a for a in APPS]
    rows = math.ceil(len(keys) / cols)
    W, H = cols * cell_w + 40, rows * 360 + 40
    sheet = Image.new("RGBA", (W, H), (0, 0, 0, 255))
    d = ImageDraw.Draw(sheet)
    try:
        font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 20)
    except OSError:
        font = ImageFont.load_default()
    for i, (key, name, colour, glyph) in enumerate(keys):
        cx = 20 + (i % cols) * cell_w
        cy = 20 + (i // cols) * 360
        p = os.path.join(OUT, "png", key)
        if not os.path.exists(os.path.join(p, "256.png")):
            continue
        b = Image.open(os.path.join(p, "256.png"))
        sheet.alpha_composite(b, (cx + (cell_w - big) // 2, cy))
        s = Image.open(os.path.join(p, f"{small}.png"))
        sx = cx + (cell_w - 24) // 2 - 50
        sheet.alpha_composite(s, (sx, cy + 270))
        s16 = Image.open(os.path.join(p, "16.png"))
        sheet.alpha_composite(s16, (sx + 40, cy + 274))
        s32 = Image.open(os.path.join(p, "32.png"))
        sheet.alpha_composite(s32, (sx + 70, cy + 266))
        tw = d.textlength(name, font=font)
        d.text((cx + (cell_w - tw) / 2, cy + 310), name, fill=(230, 230, 235, 255), font=font)
    sheet.convert("RGB").save(os.path.join(OUT, "preview.png"), optimize=True)


if __name__ == "__main__":
    main()
