"""Writes countries.ts from Natural Earth outlines (public domain).

The outlines come from the npm package world-atlas 2.0.2 (ISC) and the ISO codes
from i18n-iso-countries (MIT). Neither is needed at build time or in the app.

    npm pack world-atlas@2.0.2 i18n-iso-countries@7.14.0   # and unpack both
    python3 generate.py countries-110m.json countries-50m.json codes.json > countries.ts

Coordinates are projected here (Equal Earth, which keeps areas comparable), so
the app needs no map library. Countries too small for the 110m outlines become
a dot at the middle of their largest part.
"""
import json
import math
import sys

WIDTH = 1000
A = (1.340264, -0.081106, 0.000893, 0.003796)
M = math.sqrt(3) / 2


def project(lon, lat):
    t = math.asin(M * math.sin(math.radians(lat)))
    t2 = t * t
    t6 = t2 ** 3
    x = math.radians(lon) * math.cos(t) / (M * (A[0] + 3 * A[1] * t2 + t6 * (7 * A[2] + 9 * A[3] * t2)))
    y = t * (A[0] + A[1] * t2 + t6 * (A[2] + A[3] * t2))
    return x, y


EDGE = project(180, 0)[0]
SCALE = WIDTH / 2 / EDGE
TOP = project(0, 84)[1]


def pixel(point):
    x, y = project(*point)
    return (x + EDGE) * SCALE, (TOP - y) * SCALE


def load(path):
    topology = json.load(open(path, encoding="utf8"))
    sx, sy = topology["transform"]["scale"]
    tx, ty = topology["transform"]["translate"]
    arcs = []
    for arc in topology["arcs"]:
        x = y = 0
        points = []
        for dx, dy in arc:
            x += dx
            y += dy
            points.append((x * sx + tx, y * sy + ty))
        arcs.append(points)

    def ring(indexes):
        points = []
        for index in indexes:
            part = arcs[index] if index >= 0 else arcs[~index][::-1]
            points.extend(part[1:] if points else part)
        return points

    for country in topology["objects"]["countries"]["geometries"]:
        polygons = [country["arcs"]] if country["type"] == "Polygon" else country.get("arcs", [])
        yield country, [[pixels for r in polygon for pixels in split(ring(r))] for polygon in polygons]


def split(points):
    """Cuts a ring that crosses the 180th meridian, as in Russia and Fiji, in two."""
    turn = 0
    whole = [points[0]]
    for (before, _), (lon, lat) in zip(points, points[1:]):
        turn += 360 if lon - before < -180 else -360 if lon - before > 180 else 0
        whole.append((lon + turn, lat))
    parts = []
    for shift in (-360, 0, 360):
        inside = [(max(-180, min(180, lon + shift)), lat) for lon, lat in whole]
        if any(-180 < lon < 180 for lon, _ in inside):
            parts.append([pixel(p) for p in inside])
    return parts


# Natural Earth draws these as part of France, but they have their own codes.
OVERSEAS = {
    "GF": (-55, 2, -51, 6),
    "GP": (-62, 15.8, -60.9, 16.6),
    "MQ": (-61.3, 14.3, -60.7, 15),
    "RE": (55, -21.5, 56, -20.8),
    "YT": (45, -13.1, 45.4, -12.6),
}


def countries(path):
    for country, polygons in load(path):
        key = code(country)
        if key != "FR":
            yield key, polygons
            continue
        parts = {}
        for polygon in polygons:
            x, y = area_and_centre(polygon[0])[1]
            for part, (west, south, east, north) in OVERSEAS.items():
                (left, bottom), (right, top) = pixel((west, south)), pixel((east, north))
                if left <= x <= right and top <= y <= bottom:
                    break
            else:
                part = "FR"
            parts.setdefault(part, []).append(polygon)
        yield from parts.items()


def area_and_centre(ring):
    total = cx = cy = 0.0
    for (x0, y0), (x1, y1) in zip(ring, ring[1:] + ring[:1]):
        cross = x0 * y1 - x1 * y0
        total += cross
        cx += (x0 + x1) * cross
        cy += (y0 + y1) * cross
    if not total:
        return 0.0, ring[0]
    return abs(total / 2), (cx / 3 / total, cy / 3 / total)


def path(rings):
    out = []
    for ring in rings:
        points = [(round(x * 2), round(y * 2)) for x, y in ring]
        points = [p for i, p in enumerate(points) if i == 0 or p != points[i - 1]]
        if len(points) < 4:
            continue
        out.append(f"M{points[0][0]} {points[0][1]}l")
        steps = [f"{b[0] - a[0]} {b[1] - a[1]}" for a, b in zip(points, points[1:-1])]
        out.append(" ".join(steps).replace(" -", "-") + "z")
    return "".join(out)


codes = {numeric: alpha2 for alpha2, _, numeric, *_ in json.load(open(sys.argv[3], encoding="utf8"))}


def code(country):
    if country.get("properties", {}).get("name") == "Kosovo":
        return "XK"
    return codes.get(str(country.get("id", "")).zfill(3))


shapes = {}
unclaimed = []
for key, polygons in countries(sys.argv[1]):
    d = path([ring for polygon in polygons for ring in polygon])
    if key == "AQ" or not d:
        continue
    if key is None:
        unclaimed.append(d)
        continue
    _, centre = max(area_and_centre(polygon[0]) for polygon in polygons)
    shapes[key] = (centre, d)
dots = {}
for key, polygons in countries(sys.argv[2]):
    if key and key != "AQ" and key not in shapes and polygons:
        dots[key] = max(area_and_centre(polygon[0]) for polygon in polygons)[1]

height = round((TOP - project(0, -57)[1]) * SCALE)
print("// Generated by generate.py. Outlines: Natural Earth, public domain.")
print("// Outlines are drawn in half units: scale them by 0.5.")
print(f"export const WORLD_WIDTH = {WIDTH}\nexport const WORLD_HEIGHT = {height}")
print("/** ISO 3166-1 alpha-2 code, middle of the largest part, outline. */")
print("export const COUNTRIES: readonly (readonly [code: string, x: number, y: number, outline: string])[] = [")
for key, (centre, d) in sorted(shapes.items()):
    print(f"  ['{key}', {centre[0]:.0f}, {centre[1]:.0f}, '{d}'],")
for key, centre in sorted(dots.items()):
    print(f"  ['{key}', {centre[0]:.1f}, {centre[1]:.1f}, ''],")
print("]\n/** Areas without an ISO code, drawn as background only. */")
print("export const UNCLAIMED: readonly string[] = [")
for d in unclaimed:
    print(f"  '{d}',")
print("]")
