"""Build the static Inter fonts the UI embeds from the variable font the
mockups use (design/mockups/fonts/InterVariable.woff2).

Slint takes TTF and has no font-feature-settings, so this script:
  * makes static instances at the weights DESIGN.md uses (400, 500, 600, 650),
  * bakes tabular numerals (`tnum`) into the character map, so values and
    percentages don't jump while a slider moves,
  * keeps Latin, Greek and Cyrillic (device names); other scripts fall back to
    the system font.

Run with fontTools and brotli installed:
    python crates/ui/fonts/make-fonts.py
"""
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

HERE = Path(__file__).parent
SRC = HERE.parents[2] / "design" / "mockups" / "fonts" / "InterVariable.woff2"
WEIGHTS = {400: "Regular", 500: "Medium", 600: "SemiBold", 650: "Bold"}
UNICODES = (
    list(range(0x20, 0x7F))
    + list(range(0xA0, 0x250))  # Latin-1, Latin Extended-A/B
    + list(range(0x370, 0x400))  # Greek
    + list(range(0x400, 0x530))  # Cyrillic
    + list(range(0x2000, 0x2070))  # punctuation: dashes, quotes, ellipsis, thin spaces
    + [0x20AC, 0x2122, 0x2190, 0x2192, 0x2212, 0x2248, 0x2260, 0x2264, 0x2265, 0x00D7]
)


def freeze_tnum(font: TTFont) -> None:
    """Point the cmap at the tabular glyphs of every `tnum` substitution."""
    gsub = font["GSUB"].table
    lookups = set()
    for fr in gsub.FeatureList.FeatureRecord:
        if fr.FeatureTag == "tnum":
            lookups.update(fr.Feature.LookupListIndex)
    mapping = {}
    for i in lookups:
        for st in gsub.LookupList.Lookup[i].SubTable:
            st = getattr(st, "ExtSubTable", st)
            mapping.update(getattr(st, "mapping", {}) or {})
    for table in font["cmap"].tables:
        for cp, glyph in list(table.cmap.items()):
            if glyph in mapping:
                table.cmap[cp] = mapping[glyph]


for weight, style in WEIGHTS.items():
    font = TTFont(SRC)
    font.flavor = None
    inst = instancer.instantiateVariableFont(font, {"wght": weight, "opsz": 14}, updateFontNames=False)
    freeze_tnum(inst)
    opts = subset.Options()
    opts.layout_features = ["kern", "liga", "calt", "ccmp", "locl", "mark", "mkmk"]
    opts.name_IDs = ["*"]
    opts.notdef_outline = True
    sub = subset.Subsetter(opts)
    sub.populate(unicodes=UNICODES)
    sub.subset(inst)
    inst["OS/2"].usWeightClass = weight
    names = inst["name"]
    names.setName("Inter", 1, 3, 1, 0x409)
    names.setName(style if style in ("Regular", "Bold") else "Regular", 2, 3, 1, 0x409)
    names.setName("Inter", 16, 3, 1, 0x409)
    names.setName(style, 17, 3, 1, 0x409)
    names.setName(f"Inter {style}", 4, 3, 1, 0x409)
    names.setName(f"Inter-{style}", 6, 3, 1, 0x409)
    out = HERE / f"Inter-{style}.ttf"
    inst.save(out)
    print(out.name, out.stat().st_size)
