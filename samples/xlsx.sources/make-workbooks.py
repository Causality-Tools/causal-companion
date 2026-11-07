"""Builds the workbook reader's test file in ../xlsx/ from Office Open XML parts written by hand, with the
standard library only. Every word in it is invented. From the samples folder:
    python3 xlsx.sources/make-workbooks.py

costs.xlsx: a sheet "Cost model" (a name with a space) with an empty row 2 and an empty column D, a cell
holding a "|", a formula saved with its value, and a date; a hidden sheet "Rates"; and an empty sheet.
"""
import datetime
import zipfile
from pathlib import Path

STRINGS = ["Item", "Qty", "Cost", "Note", "Travel", "Rail | coach", "Hotel", "Total", "Start", "Day rate"]


def s(text):
    return STRINGS.index(text)


def cell(ref, value, style=None):
    """A cell: a shared string, a number, or a formula saved with its value."""
    st = f' s="{style}"' if style is not None else ""
    if isinstance(value, str):
        return f'<c r="{ref}" t="s"{st}><v>{s(value)}</v></c>'
    if isinstance(value, tuple):
        formula, saved = value
        return f'<c r="{ref}"{st}><f>{formula}</f><v>{saved}</v></c>'
    return f'<c r="{ref}"{st}><v>{value}</v></c>'


def sheet(rows):
    body = "".join(f'<row r="{n}">{"".join(cells)}</row>' for n, cells in rows)
    return (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
        '<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">'
        f"<sheetData>{body}</sheetData></worksheet>"
    )


start = (datetime.date(2026, 3, 12) - datetime.date(1899, 12, 30)).days
cost_model = sheet([
    (1, [cell("A1", "Item"), cell("B1", "Qty"), cell("C1", "Cost"), cell("E1", "Note")]),
    (3, [cell("A3", "Travel"), cell("B3", 2), cell("C3", 1440), cell("E3", "Rail | coach")]),
    (4, [cell("A4", "Hotel"), cell("B4", 1), cell("C4", 85.5)]),
    (5, [cell("A5", "Total"), cell("C5", ("SUM(C3:C4)", 1525.5))]),
    (6, [cell("A6", "Start"), cell("B6", start, style=1)]),
])
rates = sheet([(1, [cell("A1", "Day rate"), cell("B1", 950)])])
empty = sheet([])

NS = "http://schemas.openxmlformats.org"
parts = {
    "[Content_Types].xml": (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
        f'<Types xmlns="{NS}/package/2006/content-types">'
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
        '<Default Extension="xml" ContentType="application/xml"/>'
        '<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>'
        + "".join(
            f'<Override PartName="/xl/worksheets/sheet{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>'
            for i in (1, 2, 3)
        )
        + '<Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/>'
        '<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>'
        '<Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>'
        "</Types>"
    ),
    "_rels/.rels": (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
        f'<Relationships xmlns="{NS}/package/2006/relationships">'
        f'<Relationship Id="rId1" Type="{NS}/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>'
        f'<Relationship Id="rId2" Type="{NS}/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>'
        "</Relationships>"
    ),
    "docProps/core.xml": (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
        f'<cp:coreProperties xmlns:cp="{NS}/package/2006/metadata/core-properties" '
        'xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">'
        '<dcterms:modified xsi:type="dcterms:W3CDTF">2026-03-14T10:00:00Z</dcterms:modified>'
        "</cp:coreProperties>"
    ),
    "xl/workbook.xml": (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
        f'<workbook xmlns="{NS}/spreadsheetml/2006/main" xmlns:r="{NS}/officeDocument/2006/relationships">'
        "<sheets>"
        '<sheet name="Cost model" sheetId="1" r:id="rId1"/>'
        '<sheet name="Rates" sheetId="2" state="hidden" r:id="rId2"/>'
        '<sheet name="Empty" sheetId="3" r:id="rId3"/>'
        "</sheets></workbook>"
    ),
    "xl/_rels/workbook.xml.rels": (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
        f'<Relationships xmlns="{NS}/package/2006/relationships">'
        + "".join(
            f'<Relationship Id="rId{i}" Type="{NS}/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{i}.xml"/>'
            for i in (1, 2, 3)
        )
        + f'<Relationship Id="rId4" Type="{NS}/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/>'
        f'<Relationship Id="rId5" Type="{NS}/officeDocument/2006/relationships/styles" Target="styles.xml"/>'
        "</Relationships>"
    ),
    "xl/sharedStrings.xml": (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
        f'<sst xmlns="{NS}/spreadsheetml/2006/main" count="{len(STRINGS)}" uniqueCount="{len(STRINGS)}">'
        + "".join(f"<si><t>{t}</t></si>" for t in STRINGS)
        + "</sst>"
    ),
    # Style 1 is the built-in date format 14 (a day), so B6 reads as a date.
    "xl/styles.xml": (
        '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
        f'<styleSheet xmlns="{NS}/spreadsheetml/2006/main">'
        '<fonts count="1"><font/></fonts><fills count="1"><fill/></fills><borders count="1"><border/></borders>'
        '<cellStyleXfs count="1"><xf numFmtId="0"/></cellStyleXfs>'
        '<cellXfs count="2"><xf numFmtId="0"/><xf numFmtId="14" applyNumberFormat="1"/></cellXfs>'
        "</styleSheet>"
    ),
    "xl/worksheets/sheet1.xml": cost_model,
    "xl/worksheets/sheet2.xml": rates,
    "xl/worksheets/sheet3.xml": empty,
}

out = Path("xlsx")
out.mkdir(exist_ok=True)
with zipfile.ZipFile(out / "costs.xlsx", "w", zipfile.ZIP_DEFLATED) as z:
    for name, text in parts.items():
        # A fixed date on every entry, so the file is the same each time it is built.
        info = zipfile.ZipInfo(name, date_time=(2026, 3, 14, 10, 0, 0))
        info.compress_type = zipfile.ZIP_DEFLATED
        z.writestr(info, text)
