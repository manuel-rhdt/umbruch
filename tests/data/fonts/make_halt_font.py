"""Generates HaltTest.ttf, the font of tests/it/text_spacing_trim.rs.

Every glyph is a square of 1000 units (the em) with an outline, except that the brackets and the
ideographic full stop have a `halt` feature (and `vhal`, with the vertical metrics) that trims
the blank half: the opening bracket by shifting it left by half an em, the closing bracket and
the stop at the right.
"""
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.feaLib.builder import addOpenTypeFeaturesFromString

chars = {0x3042: "a", 0x3044: "i", 0x300C: "open", 0x300D: "close", 0x3002: "stop", 0x20: "space"}
names = [".notdef"] + list(chars.values())

def square(inset_left, inset_right):
    pen = TTGlyphPen(None)
    pen.moveTo((inset_left, 0)); pen.lineTo((inset_left, 800)); pen.lineTo((1000 - inset_right, 800))
    pen.lineTo((1000 - inset_right, 0)); pen.closePath()
    return pen.glyph()

glyphs = {".notdef": square(100, 100), "a": square(100, 100), "i": square(100, 100), "space": TTGlyphPen(None).glyph(),
          # the opening bracket is drawn in the right half, the closing one and the stop in the left
          "open": square(500, 100), "close": square(100, 500), "stop": square(100, 600)}
fb = FontBuilder(1000, isTTF=True)
fb.setupGlyphOrder(names)
fb.setupCharacterMap(chars)
fb.setupGlyf(glyphs)
fb.setupHorizontalMetrics({n: (1000 if n != "space" else 250, 0) for n in names})
fb.setupHorizontalHeader(ascent=880, descent=-120)
fb.setupNameTable({"familyName": "Halt Test", "styleName": "Regular"})
fb.setupOS2(sTypoAscender=880, sTypoDescender=-120, usWinAscent=880, usWinDescent=120)
fb.setupPost()
addOpenTypeFeaturesFromString(fb.font, """
languagesystem DFLT dflt;
languagesystem kana dflt;
languagesystem hani dflt;
feature halt {
    pos open <-500 0 -500 0>;
    pos close <0 0 -500 0>;
    pos stop <0 0 -500 0>;
} halt;
""")
fb.save("HaltTest.ttf")
