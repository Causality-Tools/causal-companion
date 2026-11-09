"""Builds the Word reader's nested-table test file in ../docx/ from WordprocessingML parts written by hand, with
the standard library only. Every word in it is invented. From the samples folder:
    python3 docx.sources/make-nested.py

nested-tables.docx: a partner table whose second row's cell holds a table of tasks (one figure a tracked
insertion) between two paragraphs, and whose third row's cell holds a table of sites with a table inside one of
its cells: three deep. Word ends every cell with a paragraph, so a cell whose table comes last has an empty one.
"""
import zipfile
from pathlib import Path

NS = "http://schemas.openxmlformats.org"
W = f'xmlns:w="{NS}/wordprocessingml/2006/main" xmlns:r="{NS}/officeDocument/2006/relationships"'
DECL = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
REL = f"{NS}/officeDocument/2006/relationships"
EMPTY = "<w:p></w:p>"


def para(text, inserted=False):
    run = f'<w:r><w:t xml:space="preserve">{text}</w:t></w:r>'
    if inserted:
        run = f'<w:ins w:id="1" w:author="Sam Okafor" w:date="2026-05-01T09:00:00Z">{run}</w:ins>'
    return f"<w:p>{run}</w:p>"


def cell(*content):
    return "<w:tc>" + "".join(para(c) if isinstance(c, str) else c[0] for c in content) + "</w:tc>"


def table(*rows):
    return "<w:tbl>" + "".join("<w:tr>" + "".join(r) + "</w:tr>" for r in rows) + "</w:tbl>"


tasks = table(
    [cell("Task"), cell("Months")],
    [cell("Pilot"), "<w:tc>" + para("6", inserted=True) + "</w:tc>"],
    [cell("Rollout"), cell("4")],
)
phases = table([cell("Phase one"), cell("Phase two")])
sites = table(
    [cell("Site"), cell("Detail")],
    [cell("North"), cell((phases,), (EMPTY,))],
)
partners = table(
    [cell("Partner"), cell("Role")],
    [cell("Harbour Lab"), cell("Contributes:", (tasks,), "Lead: Ann Lee")],
    [cell("Fen Works"), cell((sites,), (EMPTY,))],
)
body = para("Partners and their roles") + partners + para("After the table.")
document = f"{DECL}<w:document {W}><w:body>{body}<w:sectPr/></w:body></w:document>"


def rels(*items):
    body = "".join(f'<Relationship Id="{i}" Type="{t}" Target="{target}"/>' for i, t, target in items)
    return f'{DECL}<Relationships xmlns="{NS}/package/2006/relationships">{body}</Relationships>'


MAIN = "application/vnd.openxmlformats-officedocument.wordprocessingml"
parts = {
    "[Content_Types].xml": (
        f'{DECL}<Types xmlns="{NS}/package/2006/content-types">'
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
        '<Default Extension="xml" ContentType="application/xml"/>'
        f'<Override PartName="/word/document.xml" ContentType="{MAIN}.document.main+xml"/>'
        "</Types>"
    ),
    "_rels/.rels": rels(("rId1", f"{REL}/officeDocument", "word/document.xml")),
    "word/document.xml": document,
}

out = Path("docx")
out.mkdir(exist_ok=True)
with zipfile.ZipFile(out / "nested-tables.docx", "w", zipfile.ZIP_DEFLATED) as z:
    for name, text in parts.items():
        info = zipfile.ZipInfo(name, date_time=(2026, 5, 1, 9, 0, 0))
        info.compress_type = zipfile.ZIP_DEFLATED
        z.writestr(info, text)
