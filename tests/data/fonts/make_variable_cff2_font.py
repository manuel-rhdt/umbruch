"""Writes VariableCff2.otf, a small variable font with CFF2 outlines, with fontTools.

`A` is a block that is 100 units wide at `wght` 100 (the default) and 700 units at 900, on an
advance that grows from 200 to 800 units, and `B` is a circle that does not change.
"""

import sys

from fontTools.fontBuilder import FontBuilder
from fontTools.misc.psCharStrings import T2CharString
from fontTools.varLib.builder import buildVarData, buildVarRegionList, buildVarStore
from fontTools.ttLib import newTable
from fontTools.ttLib.tables import otTables

fb = FontBuilder(1000, isTTF=False)
fb.setupGlyphOrder([".notdef", "A", "B"])
fb.setupCharacterMap({0x41: "A", 0x42: "B"})
fb.setupNameTable({"familyName": "Umbruch CFF2 Test", "styleName": "Regular", "psName": "UmbruchCFF2Test-Regular"})
fb.setupFvar([("wght", 100, 100, 900, "Weight")], [])
circle = [600, 350, "rmoveto", 0, 138, -112, 112, -138, 0, "rrcurveto", -138, 0, -112, -112, 0, -138, "rrcurveto",
          0, -138, 112, -112, 138, 0, "rrcurveto", 138, 0, 112, 112, 0, 138, "rrcurveto"]
fb.setupCFF2(
    {
        ".notdef": T2CharString(program=[]),
        "A": T2CharString(program=[50, 0, "rmoveto", 100, 600, 1, "blend", 0, "rlineto", 0, 700, "rlineto",
                                   -100, -600, 1, "blend", 0, "rlineto"]),
        "B": T2CharString(program=circle),
    },
    regions=[{"wght": (0, 1, 1)}],
)
fb.setupHorizontalMetrics({".notdef": (500, 0), "A": (200, 50), "B": (700, 100)})
fb.setupHorizontalHeader(ascent=800, descent=-200)
regions = buildVarRegionList([{"wght": (0, 1, 1)}], ["wght"])
hvar = newTable("HVAR")
hvar.table = otTables.HVAR()
hvar.table.Version = 0x00010000
hvar.table.VarStore = buildVarStore(regions, [buildVarData([0], [[0], [600], [0]], optimize=False)])
hvar.table.AdvWidthMap = hvar.table.LsbMap = hvar.table.RsbMap = None
fb.font["HVAR"] = hvar
fb.setupOS2(sTypoAscender=800, sTypoDescender=-200, usWinAscent=800, usWinDescent=200)
fb.setupPost()
fb.font["head"].created = fb.font["head"].modified = 0
fb.font.recalcTimestamp = False
fb.save(sys.argv[1])
