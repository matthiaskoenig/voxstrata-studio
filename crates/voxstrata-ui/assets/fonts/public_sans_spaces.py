# /// script
# requires-python = ">=3.11"
# dependencies = ["fonttools==4.60.1"]
# ///
"""Take the kerning of a space with a hyphen, a soft hyphen and an en dash out of Public Sans.

The six pairs (each both ways) close up to all of the space: "is -0.5" reads "is-0.5". Run it on
the Latin subset of a new release, as converted to TrueType, before the file is committed:

    uv run public_sans_spaces.py NEW.ttf public-sans-latin.ttf

It prints how many pairs it took out (0 for a file it has been run on) and how many are left. The
test `the_font_kerns_no_space_with_a_dash` of voxstrata-ui checks the committed file for both: put
the new counts into it.
"""

import sys

from fontTools.ttLib import TTFont

SPACE = 0x20
DASHES = (0x2D, 0xAD, 0x2013)


def main(source: str, target: str) -> None:
    font = TTFont(source, recalcTimestamp=False)
    glyphs = font.getBestCmap()
    space = glyphs[SPACE]
    dashes = {glyphs[dash] for dash in DASHES}
    taken = left = classes = 0
    for lookup in font["GPOS"].table.LookupList.Lookup:
        for table in lookup.SubTable:
            table = getattr(table, "ExtSubTable", table)
            if table.LookupType != 2:
                continue
            if table.Format == 2:
                # pairs of classes: none is of a space with a dash
                classes += sum(
                    bool(pair.Value1 and getattr(pair.Value1, "XAdvance", 0))
                    for row in table.Class1Record
                    for pair in row.Class2Record
                )
                continue
            for first, pairs in zip(table.Coverage.glyphs, table.PairSet, strict=True):
                kept = [
                    pair
                    for pair in pairs.PairValueRecord
                    if not (first == space and pair.SecondGlyph in dashes)
                    and not (first in dashes and pair.SecondGlyph == space)
                ]
                taken += len(pairs.PairValueRecord) - len(kept)
                left += len(kept)
                pairs.PairValueRecord = kept
                pairs.PairValueCount = len(kept)
    font.save(target)
    print(f"{taken} pairs taken out, {left} left, and {classes} of classes")


if __name__ == "__main__":
    main(*sys.argv[1:])
