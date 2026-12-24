"""Draws the Cosmos mouse pointers and packs them into pointers.bin, which Cosmos Settings carries.

    python3 make_pointers.py [folder]     with a folder: also writes the .cur and .ani files there

Needs cairosvg and pillow. Coordinates: 256 units are the width of one pointer image.
pointers.bin is a zlib stream of: name length (u8), name, data length (u32, little endian), data, and so on."""
import io, math, struct, sys, zlib
from pathlib import Path
import cairosvg
from PIL import Image
STATIC = [32, 40, 48, 56, 64, 72, 80, 96, 128, 192, 256]
ANIM = [32, 48, 64, 128]      # Windows refuses .ani frames above about 132 KB, so no 96 here
FRAMES, RATE = 36, 2            # 36 frames, 2/60 s each
RED, BLUE, DISC = "#ff5252", "#339af0", "#263238"

def body(d, outer=28, inner=16, extra=""):
    a = f'd="{d}" stroke-linejoin="round" stroke-linecap="round" {extra}'
    return (f'<path {a} fill="#fff" stroke="#fff" stroke-width="{outer}"/>'
            f'<path {a} fill="#000" stroke="#000" stroke-width="{inner}"/>')
def lines(d, outer=24, inner=8):
    a = f'd="{d}" fill="none" stroke-linecap="round" stroke-linejoin="round"'
    return f'<path {a} stroke="#fff" stroke-width="{outer}"/><path {a} stroke="#000" stroke-width="{inner}"/>'
def g(t, s): return f'<g transform="{t}">{s}</g>'

ARROW = body("M40 113 L128 187 Q133 194 124 196 Q98 197 82 208 L53 229 Q41 235 40 222 Z")
arrow_alone = g("translate(-18 -92)", ARROW)          # tip at about (18,7)
arrow_low = g("translate(-18 -36)", ARROW)            # room for the badge
def badge(col, glyph): return f'<circle cx="152" cy="57" r="53" fill="{col}"/>' + g("translate(152 57)", glyph)
K = 'fill="none" stroke="#000" stroke-width="10" stroke-linecap="round" stroke-linejoin="round"'
X = f'<path {K} d="M-21 -21 L21 21 M21 -21 L-21 21"/>'
Q = f'<path {K} d="M-16 -17 Q-16 -33 0 -33 Q17 -33 17 -17 Q17 -7 7 -1 Q0 4 0 14"/><circle cy="32" r="6.5"/>'
PIN = '<path fill-rule="evenodd" d="M0 36 C-9 20 -25 8 -25 -9 A25 25 0 0 1 25 -9 C25 8 9 20 0 36 Z M0 -19 A10 10 0 1 0 0 1 A10 10 0 1 0 0 -19 Z"/>'
PERSON = '<circle cy="-15" r="14"/><path d="M-26 27 Q-26 6 0 6 Q26 6 26 27 Q26 31 22 31 L-22 31 Q-26 31 -26 27 Z"/>'
HEAD = "M128 44 L104 68 L123 68 L123 {b} L133 {b} L133 68 L152 68 Z"
rot = lambda a, s: g(f"rotate({a} 128 128)", s)
MOVE_D = HEAD.format(b=102)
def move():                                            # all white first, so no arrow cuts into another
    w = f'<path d="{MOVE_D}" fill="#fff" stroke="#fff" stroke-width="28" stroke-linejoin="round"/>'
    k = f'<path d="{MOVE_D}" fill="#000" stroke="#000" stroke-width="16" stroke-linejoin="round"/>'
    return "".join(rot(a, w) for a in (0, 90, 180, 270)) + "".join(rot(a, k) for a in (0, 90, 180, 270))
SIZE = body("M128 44 L104 68 L123 68 L123 188 L104 188 L128 212 L152 188 L133 188 L133 68 L152 68 Z")
HAND = body("M104 58 L112 58 L112 109 L164 117 Q176 119 176 131 L176 162 Q176 189 149 189 L117 189 Q109 189 103 183 "
            "L71 152 Q71 147 78 148 L104 158 Z")
PEN = body("M30 30 L42 72 L150 180 Q158 188 166 180 L180 166 Q188 158 180 150 L72 42 Z") + \
      '<path d="M136 166 L166 136" stroke="#fff" stroke-width="7" stroke-linecap="round"/>'
CROSS = lines("M128 57 V199 M57 128 H199")
IBEAM = lines("M128 69 V187 M104 69 H152 M104 187 H152")
UP = body("M128 26 L84 76 L118 76 L118 200 L138 200 L138 76 L172 76 Z")

def spinner(cx, cy, r, t):
    """Dark disc with a blue dot that grows to an arc and back while it goes round."""
    e = lambda x: x * x * (3 - 2 * x)
    head = 360 * e(min(1, t / .62)) + 360 * t
    tail = 360 * e(max(0, (t - .38) / .62)) + 360 * t
    rr, w = r * .75, r * .2
    p = lambda a: (cx + rr * math.sin(math.radians(a)), cy - rr * math.cos(math.radians(a)))
    span = max(head - tail, .5)
    (x0, y0), (x1, y1) = p(tail), p(tail + span)
    return (f'<circle cx="{cx}" cy="{cy}" r="{r}" fill="{DISC}" fill-opacity=".92"/>'
            f'<path d="M{x0:.3f} {y0:.3f} A{rr} {rr} 0 {int(span > 180)} 1 {x1:.3f} {y1:.3f}" fill="none" '
            f'stroke="#448aff" stroke-width="{w}" stroke-linecap="round"/>')

def render(svg, n, snap=False):
    # crisp centre line: move by half a pixel when the line is an odd number of pixels wide
    off = (128 / n) if snap and round(24 * n / 256) % 2 else 0
    s = (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" width="{n*4}" height="{n*4}">'
         f'<g transform="translate({off} {off})">{svg}</g></svg>')
    im = Image.open(io.BytesIO(cairosvg.svg2png(s.encode()))).convert("RGBA")
    return im.convert("RGBa").reduce(4).convert("RGBA")

def cur(images, hot):
    """CUR data; 32-bit DIBs with a mask, which every Windows version reads."""
    head, blobs, pos = struct.pack("<HHH", 0, 2, len(images)), [], 6 + 16 * len(images)
    for im in images:
        n = im.width
        px = im.transpose(Image.FLIP_TOP_BOTTOM).tobytes("raw", "BGRA")
        a = im.getchannel("A").transpose(Image.FLIP_TOP_BOTTOM).point(lambda v: 255 if v == 0 else 0).convert("1", dither=0)
        raw, w = a.tobytes(), (n + 7) // 8
        pad = b"\0" * (-w % 4)
        mask = b"".join(raw[i*w:(i+1)*w] + pad for i in range(n))
        d = struct.pack("<IiiHHIIiiII", 40, n, n * 2, 1, 32, 0, len(px) + len(mask), 0, 0, 0, 0) + px + mask
        hx, hy = (min(n - 1, int(h * n / 256)) for h in hot)
        head += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, hx, hy, len(d), pos)
        pos += len(d); blobs.append(d)
    return head + b"".join(blobs)

def chunk(t, d): return t + struct.pack("<I", len(d)) + d + b"\0" * (len(d) % 2)
def ani(frames):
    h = struct.pack("<9I", 36, len(frames), len(frames), 0, 0, 0, 0, RATE, 1)
    b = b"ACON" + chunk(b"anih", h) + chunk(b"LIST", b"fram" + b"".join(chunk(b"icon", f) for f in frames))
    return chunk(b"RIFF", b)

TIP = (18, 8); LOW = (18, 64); MID = (128, 128)
STATICS = {
 "arrow": (arrow_alone, TIP), "help": (arrow_low + badge(BLUE, Q), LOW), "unavailable": (arrow_low + badge(RED, X), LOW),
 "pin": (arrow_low + badge(BLUE, PIN), LOW), "person": (arrow_low + badge(BLUE, PERSON), LOW),
 "cross": (CROSS, MID), "text": (IBEAM, MID), "move": (move(), MID), "link": (HAND, (108, 46)), "pen": (PEN, (22, 22)),
 "up": (UP, (128, 14)), "size-ns": (SIZE, MID), "size-we": (rot(90, SIZE), MID),
 "size-nwse": (rot(-45, SIZE), MID), "size-nesw": (rot(45, SIZE), MID)}
ANIMS = {"busy": (lambda t: spinner(128, 128, 83, t), MID),
         "working": (lambda t: arrow_low + spinner(152, 57, 53, t), LOW)}

def pointer_files():
    for k, (s, h) in STATICS.items():
        yield f"cosmos-{k}.cur", cur([render(s, n, k in ("cross", "text")) for n in STATIC], h)
    for k, (f, h) in ANIMS.items():
        yield f"cosmos-{k}.ani", ani([cur([render(f(i / FRAMES), n) for n in ANIM], h) for i in range(FRAMES)])

if __name__ == "__main__":
    files = dict(pointer_files())
    raw = b"".join(bytes([len(n)]) + n.encode() + struct.pack("<I", len(d)) + d for n, d in files.items())
    (Path(__file__).parent / "pointers.bin").write_bytes(zlib.compress(raw, 9))
    if len(sys.argv) > 1:
        out = Path(sys.argv[1]); out.mkdir(parents=True, exist_ok=True)
        for n, d in files.items(): (out / n).write_bytes(d)
