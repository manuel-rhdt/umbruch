"""Colour for the comparison page: ICC profiles of sRGB and Display P3, proofs in Display P3, maps of
the colours outside of sRGB, and a list of the colour spaces in a PDF.

The proofs of the other chapters are sRGB, which clips every colour that sRGB cannot hold: a page in
Display P3 and the same page clipped to sRGB give the same PNG. The colour chapter is rendered in
Display P3 instead (`pdftoppm -displayprofile`), and the PNG carries the profile, so that a screen of a
wide gamut shows the colours. The gamut map shows on any screen where the colours outside of sRGB are.
"""

import struct
from pathlib import Path

import numpy as np
from PIL import Image
from pypdf import PdfReader
from pypdf.generic import ArrayObject, ContentStream, NameObject

# Linear-light RGB to CIE XYZ (D65), as CSS Color 4 has them.
SRGB_TO_XYZ = np.array([
    [0.41239079926595934, 0.357584339383878, 0.1804807884018343],
    [0.21263900587151027, 0.715168678767756, 0.07219231536073371],
    [0.01933081871559182, 0.11919477979462598, 0.9505321522496607],
])
P3_TO_XYZ = np.array([
    [0.4865709486482162, 0.26566769316909306, 0.1982172852343625],
    [0.2289745640697488, 0.6917385218365064, 0.079286914093745],
    [0.0, 0.04511338185890264, 1.043944368900976],
])
# Bradford adaptation from D65 to the D50 of the ICC connection space.
D65_TO_D50 = np.array([
    [1.0479298208405488, 0.022946793341019088, -0.05019222954313557],
    [0.029627815688159344, 0.990434484573249, -0.01707382502938514],
    [-0.009243058152591178, 0.015055144896577895, 0.7518742899580008],
])
D50 = (0.9642, 1.0, 0.8249)
# The sRGB curve as an ICC parametric curve of type 3: g, a, b, c, d.
SRGB_CURVE = (2.4, 1 / 1.055, 0.055 / 1.055, 1 / 12.92, 0.04045)


def srgb_decode(encoded: np.ndarray) -> np.ndarray:
    """The sRGB curve (which Display P3 shares), extended to negative values by symmetry."""
    magnitude = np.abs(encoded)
    linear = np.where(magnitude <= 0.04045, magnitude / 12.92, ((magnitude + 0.055) / 1.055) ** 2.4)
    return np.sign(encoded) * linear


def srgb_encode(linear: np.ndarray) -> np.ndarray:
    magnitude = np.abs(linear)
    encoded = np.where(magnitude <= 0.0031308, magnitude * 12.92, 1.055 * magnitude ** (1 / 2.4) - 0.055)
    return np.sign(linear) * encoded


def p3_to_linear_srgb(p3: np.ndarray) -> np.ndarray:
    """Encoded Display P3 to linear-light, unclipped sRGB (outside of 0 to 1 where sRGB cannot hold it)."""
    return srgb_decode(p3) @ (np.linalg.inv(SRGB_TO_XYZ) @ P3_TO_XYZ).T


def _s15(value: float) -> bytes:
    return struct.pack(">i", round(value * 65536))


def _tag_mluc(text: str) -> bytes:
    encoded = text.encode("utf-16-be")
    return b"mluc" + bytes(4) + struct.pack(">II", 1, 12) + b"enUS" + struct.pack(">II", len(encoded), 28) + encoded


def _pad(data: bytes) -> bytes:
    return data + bytes(-len(data) % 4)


def rgb_profile(name: str, to_xyz: np.ndarray) -> bytes:
    """An ICC (version 4) display profile of an RGB space with these primaries (linear RGB to XYZ D65)
    and the sRGB curve, as Display P3 and sRGB have it."""
    columns = D65_TO_D50 @ to_xyz
    curve = b"para" + bytes(4) + struct.pack(">HH", 3, 0) + b"".join(map(_s15, SRGB_CURVE))
    xyz = lambda values: b"XYZ " + bytes(4) + b"".join(map(_s15, values))  # noqa: E731
    tags = [
        (b"desc", _tag_mluc(name)),
        (b"cprt", _tag_mluc("No copyright, use freely")),
        (b"wtpt", xyz(D50)),
        (b"chad", b"sf32" + bytes(4) + b"".join(_s15(v) for v in D65_TO_D50.flatten())),
        (b"rXYZ", xyz(columns[:, 0])),
        (b"gXYZ", xyz(columns[:, 1])),
        (b"bXYZ", xyz(columns[:, 2])),
        (b"rTRC", curve), (b"gTRC", curve), (b"bTRC", curve),
    ]
    offset = 128 + 4 + 12 * len(tags)
    table, data, shared = [], b"", {}
    for signature, body in tags:
        if body not in shared:
            shared[body] = offset + len(data)
            data += _pad(body)
        table.append(signature + struct.pack(">II", shared[body], len(body)))
    body = struct.pack(">I", len(tags)) + b"".join(table) + data
    header = (struct.pack(">I", 128 + len(body)) + bytes(4) + bytes([4, 0x30, 0, 0]) + b"mntrRGB XYZ "
              + struct.pack(">6H", 2026, 1, 1, 0, 0, 0) + b"acsp" + bytes(28)
              + b"".join(map(_s15, D50)) + bytes(4) + bytes(16) + bytes(28))
    assert len(header) == 128
    return header + body


def display_p3_profile() -> bytes:
    return rgb_profile("Display P3", P3_TO_XYZ)


def srgb_profile() -> bytes:
    return rgb_profile("sRGB", SRGB_TO_XYZ)


def write_profiles(folder: Path) -> tuple[Path, Path]:
    """Writes the profiles of Display P3 and sRGB to `folder`, for `pdftoppm`."""
    folder.mkdir(parents=True, exist_ok=True)
    p3, srgb = folder / "display-p3.icc", folder / "srgb.icc"
    p3.write_bytes(display_p3_profile())
    srgb.write_bytes(srgb_profile())
    return p3, srgb


def tag_display_p3(png: Path) -> None:
    """Gives the PNG (whose pixels are Display P3) the profile of Display P3."""
    with Image.open(png) as image:
        image = image.convert("RGB")
    image.save(png, icc_profile=display_p3_profile(), optimize=True)


def gamut_map(p3_png: Path, out: Path) -> float:
    """Writes a map of the Display P3 picture `p3_png`: the picture in grey, and hatched where its
    colour is outside of sRGB. Returns the share of the pixels that are outside."""
    with Image.open(p3_png) as image:
        p3 = np.asarray(image.convert("RGB"), dtype=np.float64) / 255
    linear = p3_to_linear_srgb(p3)
    # A colour that sRGB holds comes back from 8 bits of Display P3 within about 0.006 in linear light
    # (half a step, times the slope of the curve and the matrix). The test is in linear light: in the
    # encoding, the steep curve near black would make that rounding of a primary of sRGB look like a
    # colour outside of it.
    tolerance = 0.01
    outside = ((linear < -tolerance) | (linear > 1 + tolerance)).any(axis=2)
    luminance = np.clip(linear, 0, 1) @ SRGB_TO_XYZ[1]
    grey = 0.62 + 0.38 * srgb_encode(luminance)
    picture = np.repeat(grey[..., None], 3, axis=2)
    rows, cols = np.indices(outside.shape)
    stripe = ((rows + cols) // 4) % 2 == 0
    hatch = np.where(stripe[..., None], [0.85, 0.0, 0.45], [1.0, 0.86, 0.93])
    picture = np.where(outside[..., None], hatch, picture)
    Image.fromarray((picture * 255).round().astype(np.uint8)).save(out, optimize=True)
    return float(outside.mean())


def _profile_tag(profile: bytes, wanted: bytes) -> bytes | None:
    count = struct.unpack_from(">I", profile, 128)[0]
    for index in range(count):
        signature, offset, size = struct.unpack_from(">4sII", profile, 132 + 12 * index)
        if signature == wanted:
            return profile[offset:offset + size]
    return None


# The primaries of the profiles that the colour chapter meets, adapted to D50 as a profile has them.
REC2020_TO_XYZ = np.array([
    [0.6369580483012914, 0.14461690358620832, 0.1688809751641721],
    [0.2627002120112671, 0.6779980715188708, 0.05930171646986196],
    [0.0, 0.028072693049087428, 1.060985057710791],
])
KNOWN_PRIMARIES = {"sRGB": SRGB_TO_XYZ, "Display P3": P3_TO_XYZ, "Rec. 2020": REC2020_TO_XYZ}


def profile_name(profile: bytes) -> str:
    """The name of an RGB space of an ICC profile: sRGB, Display P3 or Rec. 2020 if it has their
    primaries (whatever its description says), else its description."""
    columns = []
    for tag in (b"rXYZ", b"gXYZ", b"bXYZ"):
        data = _profile_tag(profile, tag)
        if data is None or len(data) < 20:
            break
        columns.append([value / 65536 for value in struct.unpack_from(">3i", data, 8)])
    if len(columns) == 3:
        matrix = np.array(columns).T
        for name, to_xyz in KNOWN_PRIMARIES.items():
            if np.abs(matrix - D65_TO_D50 @ to_xyz).max() < 0.003:
                return name
    tag = _profile_tag(profile, b"desc") or b""
    if tag[:4] == b"mluc":
        length, start = struct.unpack_from(">II", tag, 20)
        return tag[start:start + length].decode("utf-16-be").strip("\0").strip()
    if tag[:4] == b"desc":
        length = struct.unpack_from(">I", tag, 8)[0]
        return tag[12:12 + length].decode("latin-1").strip("\0").strip()
    return "unnamed"


def color_spaces(pdf: Path) -> list[str]:
    """The colour spaces that the pages of the PDF paint in, other than device RGB: the RGB spaces of
    ICC profiles (by `profile_name`), and CIELAB. A space counts if the content selects it (`cs`, `CS`),
    an image, a shading or a pattern is in it, or it is the `DefaultRGB` that device RGB means; a space
    that the resources only declare does not."""
    reader = PdfReader(pdf)
    found: list[str] = []
    seen: set[int] = set()

    def add(name: str) -> None:
        if name not in found:
            found.append(name)

    def describe(space) -> None:
        space = space.get_object() if space is not None else None
        if not isinstance(space, ArrayObject) or not space:
            return
        kind = space[0]
        if kind == "/ICCBased":
            add(profile_name(space[1].get_object().get_data()))
        elif kind == "/Lab":
            add("CIELAB")
        elif kind == "/Indexed":
            describe(space[1])
        elif kind in ("/Separation", "/DeviceN"):
            describe(space[2])

    def walk(resources, content) -> None:
        resources = resources.get_object() if resources is not None else {}
        spaces = resources.get("/ColorSpace", {})
        spaces = spaces.get_object() if spaces else {}
        if "/DefaultRGB" in spaces:
            describe(spaces["/DefaultRGB"])
        if content is not None:
            for operands, operator in ContentStream(content, reader).operations:
                if operator in (b"cs", b"CS") and operands and isinstance(operands[0], NameObject):
                    if operands[0] in spaces:
                        describe(spaces[operands[0]])
        for xobject in (resources.get("/XObject") or {}).values():
            xobject = xobject.get_object()
            if id(xobject) in seen:
                continue
            seen.add(id(xobject))
            if xobject.get("/Subtype") == "/Image":
                describe(xobject.get("/ColorSpace"))
            elif xobject.get("/Subtype") == "/Form":
                walk(xobject.get("/Resources"), xobject)
        for shading in (resources.get("/Shading") or {}).values():
            describe(shading.get_object().get("/ColorSpace"))
        for pattern in (resources.get("/Pattern") or {}).values():
            pattern = pattern.get_object()
            if "/Shading" in pattern:
                describe(pattern["/Shading"].get_object().get("/ColorSpace"))
            elif id(pattern) not in seen:
                seen.add(id(pattern))
                walk(pattern.get("/Resources"), pattern)

    for page in reader.pages:
        walk(page.get("/Resources"), page.get_contents())
    return found


def write_hue_image(path: Path, width: int = 960, height: int = 300) -> None:
    """A PNG of every hue at the full saturation of Display P3 (left to right), fading to white (top to
    bottom), with the profile of Display P3: most of it is outside of sRGB."""
    hue = np.linspace(0, 6, width, endpoint=False)
    # the encoded channels of the hue at full saturation: the edges of the RGB cube, as HSV has them
    channels = np.stack([np.clip(np.abs((hue + shift) % 6 - 3) - 1, 0, 1) for shift in (0, 4, 2)], axis=-1)
    fade = np.linspace(0, 1, height)[:, None, None] ** 1.5
    pixels = channels[None, :, :] * (1 - fade) + fade
    image = Image.fromarray((pixels * 255).round().astype(np.uint8))
    image.save(path, icc_profile=display_p3_profile(), optimize=True)
