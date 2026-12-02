#!/usr/bin/env python3
"""Regenerate every ShowOff logo export from the sources in design/logo.

Inputs (this folder):
  mark.src.svg      the mark, drawn with strokes and gap cutters
  app-icon.src.svg  the app icon frame with an empty "mark-slot" group

Outputs:
  showoff_flutter/assets/brand/mark.svg
  showoff_flutter/assets/brand/butterfly.svg
  showoff_flutter/macos/Runner/Assets.xcassets/AppIcon.appiconset/app_icon_*.png
  showoff_flutter/macos/Runner/Assets.xcassets/StatusMark.imageset/status_mark.pdf
  design/logo/app-icon.svg (the composed icon, for reference)

Needs Inkscape 1.x (CLI) and Python 3 standard library only. Inkscape does
the stroke-to-path and boolean work; this script then bakes transforms and
rewrites every path as absolute M/L/C/Z with a plain fill attribute, so the
brand SVGs suit a minimal renderer (no arcs, transforms, styles or groups).
"""
import math
import os
import re
import shutil
import subprocess
import sys
import tempfile
import xml.etree.ElementTree as ET

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.normpath(os.path.join(HERE, "..", ".."))
BRAND = os.path.join(REPO, "showoff_flutter", "assets", "brand")
XCASSETS = os.path.join(REPO, "showoff_flutter", "macos", "Runner", "Assets.xcassets")
SVG_NS = "http://www.w3.org/2000/svg"
ET.register_namespace("", SVG_NS)

HAND = "#8e8e93"         # hand in mark.svg: mid grey, holds on light and dark
ICON_HAND = "#E5E5EA"    # hand in the app icon: light neutral on the dark body
YELLOW = "#f5c542"
DARK = "#c8901a"
STATUS_HEIGHT_PT = 18
STATUS_ANTENNA_WIDTH = 7  # thicker than the mark's 5 so they survive at 18 px

STATUS_CONTENTS = """{
  "images" : [
    {
      "filename" : "status_mark.pdf",
      "idiom" : "universal"
    }
  ],
  "info" : {
    "author" : "xcode",
    "version" : 1
  },
  "properties" : {
    "preserves-vector-representation" : true,
    "template-rendering-intent" : "template"
  }
}
"""

MARK_ACTIONS = ";".join([
    "select-all:all", "object-to-path", "object-stroke-to-path", "select-clear",
    # Each cut sits above the finger it cuts, so difference removes it from
    # that finger (Inkscape keeps the lower object's id).
    "select-by-id:finger1,cut2", "path-difference", "select-clear",
    "select-by-id:finger1,cut3a", "path-difference", "select-clear",
    "select-by-id:finger2,cut3b", "path-difference", "select-clear",
    "select-by-id:finger1,finger2,finger3,palm,thumb", "path-union", "select-clear",
])


def inkscape():
    exe = shutil.which("inkscape") or "/Applications/Inkscape.app/Contents/MacOS/inkscape"
    if not os.path.exists(exe):
        sys.exit("Inkscape 1.x is required (brew install --cask inkscape, or the app).")
    return exe


def run(args):
    subprocess.run(args, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


# --------------------------------------------------------------- geometry

def mat_mul(a, b):
    return (a[0] * b[0] + a[2] * b[1], a[1] * b[0] + a[3] * b[1],
            a[0] * b[2] + a[2] * b[3], a[1] * b[2] + a[3] * b[3],
            a[0] * b[4] + a[2] * b[5] + a[4], a[1] * b[4] + a[3] * b[5] + a[5])


IDENTITY = (1, 0, 0, 1, 0, 0)


def parse_transform(text):
    m = IDENTITY
    for name, args in re.findall(r"(\w+)\s*\(([^)]*)\)", text or ""):
        v = [float(x) for x in re.findall(r"-?[\d.]+(?:e-?\d+)?", args)]
        if name == "matrix":
            t = tuple(v)
        elif name == "translate":
            t = (1, 0, 0, 1, v[0], v[1] if len(v) > 1 else 0)
        elif name == "scale":
            t = (v[0], 0, 0, v[1] if len(v) > 1 else v[0], 0, 0)
        elif name == "rotate":
            a = math.radians(v[0])
            t = (math.cos(a), math.sin(a), -math.sin(a), math.cos(a), 0, 0)
            if len(v) == 3:
                t = mat_mul(mat_mul((1, 0, 0, 1, v[1], v[2]), t), (1, 0, 0, 1, -v[1], -v[2]))
        elif name == "skewX":
            t = (1, 0, math.tan(math.radians(v[0])), 1, 0, 0)
        elif name == "skewY":
            t = (1, math.tan(math.radians(v[0])), 0, 1, 0, 0)
        else:
            raise ValueError(name)
        m = mat_mul(m, t)
    return m


def arc_to_cubics(x1, y1, rx, ry, phi, fa, fs, x2, y2):
    """SVG endpoint arc to a list of cubic segments ((c1, c2, end), ...)."""
    if rx == 0 or ry == 0:
        return [((x1, y1), (x2, y2), (x2, y2))]
    rx, ry = abs(rx), abs(ry)
    p = math.radians(phi)
    cp, sp = math.cos(p), math.sin(p)
    dx, dy = (x1 - x2) / 2, (y1 - y2) / 2
    x1p, y1p = cp * dx + sp * dy, -sp * dx + cp * dy
    lam = (x1p / rx) ** 2 + (y1p / ry) ** 2
    if lam > 1:
        rx, ry = rx * math.sqrt(lam), ry * math.sqrt(lam)
    num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p
    den = rx * rx * y1p * y1p + ry * ry * x1p * x1p
    co = math.sqrt(max(0, num / den)) if den else 0
    if fa == fs:
        co = -co
    cxp, cyp = co * rx * y1p / ry, -co * ry * x1p / rx
    cx = cp * cxp - sp * cyp + (x1 + x2) / 2
    cy = sp * cxp + cp * cyp + (y1 + y2) / 2

    def ang(ux, uy, vx, vy):
        a = math.atan2(ux * vy - uy * vx, ux * vx + uy * vy)
        return a

    t1 = ang(1, 0, (x1p - cxp) / rx, (y1p - cyp) / ry)
    dt = ang((x1p - cxp) / rx, (y1p - cyp) / ry, (-x1p - cxp) / rx, (-y1p - cyp) / ry)
    if not fs and dt > 0:
        dt -= 2 * math.pi
    elif fs and dt < 0:
        dt += 2 * math.pi
    n = max(1, int(math.ceil(abs(dt) / (math.pi / 2) - 1e-9)))
    d = dt / n
    k = 4 / 3 * math.tan(d / 4)
    out = []

    def pt(t):
        return (cx + rx * math.cos(t) * cp - ry * math.sin(t) * sp,
                cy + rx * math.cos(t) * sp + ry * math.sin(t) * cp)

    def deriv(t):
        return (-rx * math.sin(t) * cp - ry * math.cos(t) * sp,
                -rx * math.sin(t) * sp + ry * math.cos(t) * cp)

    for i in range(n):
        a, b = t1 + i * d, t1 + (i + 1) * d
        pa, pb, da, db = pt(a), pt(b), deriv(a), deriv(b)
        out.append(((pa[0] + k * da[0], pa[1] + k * da[1]),
                    (pb[0] - k * db[0], pb[1] - k * db[1]), pb))
    out[-1] = (out[-1][0], out[-1][1], (x2, y2))
    return out


def parse_path(d):
    """Return subpaths as lists of segments: ('M', p) ('L', p) ('C', c1, c2, p) ('Z',)."""
    toks = re.findall(r"[MmLlHhVvCcSsQqTtAaZz]|-?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?", d)
    i, cmd = 0, None
    cur = start = (0.0, 0.0)
    last_c = last_q = None
    segs = []

    def num():
        nonlocal i
        v = float(toks[i]); i += 1
        return v

    while i < len(toks):
        if re.match(r"[A-Za-z]", toks[i]):
            cmd = toks[i]; i += 1
            if cmd in "Zz":
                segs.append(("Z",)); cur = start; last_c = last_q = None
                continue
        rel = cmd.islower()
        C = cmd.upper()
        ox, oy = cur if rel else (0, 0)
        if C == "M":
            cur = start = (ox + num(), oy + num()); segs.append(("M", cur))
            cmd = "l" if rel else "L"; last_c = last_q = None
        elif C == "L":
            cur = (ox + num(), oy + num()); segs.append(("L", cur)); last_c = last_q = None
        elif C == "H":
            cur = ((ox if rel else 0) + num(), cur[1]); segs.append(("L", cur)); last_c = last_q = None
        elif C == "V":
            cur = (cur[0], (oy if rel else 0) + num()); segs.append(("L", cur)); last_c = last_q = None
        elif C == "C":
            c1 = (ox + num(), oy + num()); c2 = (ox + num(), oy + num()); p = (ox + num(), oy + num())
            segs.append(("C", c1, c2, p)); cur = p; last_c = c2; last_q = None
        elif C == "S":
            c1 = (2 * cur[0] - last_c[0], 2 * cur[1] - last_c[1]) if last_c else cur
            c2 = (ox + num(), oy + num()); p = (ox + num(), oy + num())
            segs.append(("C", c1, c2, p)); cur = p; last_c = c2; last_q = None
        elif C in "QT":
            if C == "Q":
                q = (ox + num(), oy + num())
            else:
                q = (2 * cur[0] - last_q[0], 2 * cur[1] - last_q[1]) if last_q else cur
            p = (ox + num(), oy + num())
            c1 = (cur[0] + 2 / 3 * (q[0] - cur[0]), cur[1] + 2 / 3 * (q[1] - cur[1]))
            c2 = (p[0] + 2 / 3 * (q[0] - p[0]), p[1] + 2 / 3 * (q[1] - p[1]))
            segs.append(("C", c1, c2, p)); cur = p; last_q = q; last_c = None
        elif C == "A":
            rx, ry, phi, fa, fs = num(), num(), num(), num(), num()
            p = (ox + num(), oy + num())
            for c1, c2, e in arc_to_cubics(cur[0], cur[1], rx, ry, phi, int(fa), int(fs), p[0], p[1]):
                segs.append(("C", c1, c2, e))
            cur = p; last_c = last_q = None
    return segs


def apply(m, p):
    return (m[0] * p[0] + m[2] * p[1] + m[4], m[1] * p[0] + m[3] * p[1] + m[5])


def transform_segs(segs, m):
    return [(s[0],) + tuple(apply(m, p) for p in s[1:]) for s in segs]


def fmt(v):
    s = f"{v:.2f}".rstrip("0").rstrip(".")
    return "0" if s in ("-0", "") else s


def segs_to_d(segs):
    out = []
    for s in segs:
        if s[0] == "Z":
            out.append("Z")
        else:
            out.append(s[0] + " ".join(f"{fmt(x)},{fmt(y)}" for x, y in s[1:]))
    return " ".join(out)


def bbox(paths):
    xs, ys = [], []
    for _, segs in paths:
        cur = None
        for s in segs:
            if s[0] in "ML":
                cur = s[1]; xs.append(cur[0]); ys.append(cur[1])
            elif s[0] == "C":
                p0, (c1, c2, p3) = cur, s[1:]
                for k in range(21):
                    t = k / 20; u = 1 - t
                    xs.append(u**3 * p0[0] + 3 * u * u * t * c1[0] + 3 * u * t * t * c2[0] + t**3 * p3[0])
                    ys.append(u**3 * p0[1] + 3 * u * u * t * c1[1] + 3 * u * t * t * c2[1] + t**3 * p3[1])
                cur = p3
    return min(xs), min(ys), max(xs), max(ys)


# --------------------------------------------------------------- flattening

def style_of(el):
    st = dict(kv.split(":", 1) for kv in (el.get("style") or "").split(";") if ":" in kv)
    for k in ("fill", "fill-rule", "opacity", "fill-opacity"):
        if el.get(k) is not None and k not in st:
            st[k] = el.get(k)
    return st


def collect(el, m, fill, rule, out):
    tag = el.tag.split("}")[-1]
    if tag in ("defs", "metadata", "title", "desc") or el.tag is ET.Comment:
        return
    m = mat_mul(m, parse_transform(el.get("transform")))
    st = style_of(el)
    fill = st.get("fill", fill)
    rule = st.get("fill-rule", rule)
    if tag == "path":
        if fill and fill != "none":
            out.append(((fill.lower(), rule), transform_segs(parse_path(el.get("d")), m)))
        return
    if tag not in ("svg", "g"):
        raise ValueError(f"unexpected <{tag}> after flattening")
    for child in el:
        collect(child, m, fill, rule, out)


def flatten(svg_root, actions, tmp, name):
    """Run Inkscape's path work on an ElementTree root, return [(fill, segs)]."""
    src = os.path.join(tmp, name + ".in.svg")
    dst = os.path.join(tmp, name + ".out.svg")
    ET.ElementTree(svg_root).write(src)
    run([inkscape(), src, "--actions=" + actions + ";export-plain-svg;export-filename:" + dst + ";export-do"])
    out = []
    collect(ET.parse(dst).getroot(), IDENTITY, "#000000", "nonzero", out)
    return out


def write_svg(path, paths, viewbox="0 0 256 256", extra=""):
    lines = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{viewbox}"{extra}>']
    for (fill, rule), segs in paths:
        r = ' fill-rule="evenodd"' if rule == "evenodd" else ""
        lines.append(f'  <path fill="{fill.upper()}"{r} d="{segs_to_d(segs)}"/>')
    lines.append("</svg>\n")
    with open(path, "w") as f:
        f.write("\n".join(lines))


def find(root, id_):
    for el in root.iter():
        if el.get("id") == id_:
            return el
    raise KeyError(id_)


def fit(paths, box, margin):
    """Scale and centre paths into a (w, h) box with a margin."""
    x0, y0, x1, y1 = bbox(paths)
    w, h = box
    s = min((w - 2 * margin) / (x1 - x0), (h - 2 * margin) / (y1 - y0))
    m = (s, 0, 0, s, w / 2 - s * (x0 + x1) / 2, h / 2 - s * (y0 + y1) / 2)
    return [(f, transform_segs(segs, m)) for f, segs in paths]


# --------------------------------------------------------------- main

def main():
    tmp = tempfile.mkdtemp(prefix="showoff-logo-")
    try:
        mark_src = os.path.join(HERE, "mark.src.svg")

        # 1. The mark.
        mark = flatten(ET.parse(mark_src).getroot(), MARK_ACTIONS, tmp, "mark")
        colours = {f for (f, _), _ in mark}
        assert colours <= {HAND, YELLOW, DARK}, colours
        write_svg(os.path.join(BRAND, "mark.svg"), mark)

        # 2. The butterfly alone, upright, centred in the same 256 box.
        root = ET.parse(mark_src).getroot()
        bfly_group = find(root, "butterfly")
        bfly_group.set("transform", "translate(128,128)")
        for el in list(root):
            root.remove(el)
        root.append(bfly_group)
        bfly = flatten(root, "select-all:all;object-to-path;object-stroke-to-path", tmp, "butterfly")
        write_svg(os.path.join(BRAND, "butterfly.svg"), fit(bfly, (256, 256), 28))

        # 3. Status item: the butterfly as one black template shape, 18 pt tall.
        find(root, "antennae").set("stroke-width", str(STATUS_ANTENNA_WIDTH))
        status = flatten(root, "select-all:all;object-to-path;object-stroke-to-path", tmp, "status")
        status = [(("#000000", rule), segs) for (_, rule), segs in status]
        x0, y0, x1, y1 = bbox(status)
        h = STATUS_HEIGHT_PT
        w = math.ceil(h * (x1 - x0) / (y1 - y0) + 0.5)
        status = fit(status, (w * 10, h * 10), 3)  # 0.3 pt clear edge, 10 units per pt
        status_svg = os.path.join(tmp, "status.svg")
        write_svg(status_svg, status, f"0 0 {w * 10} {h * 10}", f' width="{w}pt" height="{h}pt"')
        imageset = os.path.join(XCASSETS, "StatusMark.imageset")
        os.makedirs(imageset, exist_ok=True)
        run([inkscape(), status_svg, "--export-type=pdf", "--export-filename=" + os.path.join(imageset, "status_mark.pdf")])
        with open(os.path.join(imageset, "Contents.json"), "w") as f:
            f.write(STATUS_CONTENTS)

        # 4. App icon: frame plus the mark with the hand recoloured.
        icon = ET.parse(os.path.join(HERE, "app-icon.src.svg")).getroot()
        slot = find(icon, "mark-slot")
        for (fill, rule), segs in mark:
            p = ET.SubElement(slot, f"{{{SVG_NS}}}path")
            p.set("fill", ICON_HAND if fill == HAND else fill.upper())
            if rule == "evenodd":
                p.set("fill-rule", "evenodd")
            p.set("d", segs_to_d(segs))
        icon_svg = os.path.join(HERE, "app-icon.svg")
        ET.ElementTree(icon).write(icon_svg)
        iconset = os.path.join(XCASSETS, "AppIcon.appiconset")
        for size in (16, 32, 64, 128, 256, 512, 1024):
            run([inkscape(), icon_svg, "--export-type=png", f"--export-width={size}", f"--export-height={size}",
                 "--export-background-opacity=0",
                 "--export-filename=" + os.path.join(iconset, f"app_icon_{size}.png")])
        print("Wrote mark.svg, butterfly.svg, StatusMark.imageset/status_mark.pdf, "
              "AppIcon.appiconset/app_icon_{16..1024}.png and design/logo/app-icon.svg")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
