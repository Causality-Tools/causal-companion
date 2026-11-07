"""Builds the deck reader's test file in ../pptx/ from PresentationML parts written by hand, with the
standard library only. It holds the parts a reader needs (no master, layout or theme), so it is a test
file, not one to open in PowerPoint. Every word in it is invented. From the samples folder:
    python3 pptx.sources/make-decks.py

deck.pptx lists slide2.xml first, so the deck's order is not the file names' order. Slide 1 (slide2.xml):
a centred title, a body, a group of two text boxes, a slide number, and notes. Slide 2 (slide1.xml): a
title and a table with a merged cell and a "|". Slide 3 (slide3.xml): hidden, with no title.
"""
import zipfile
from pathlib import Path

NS = "http://schemas.openxmlformats.org"
P = f'xmlns:a="{NS}/drawingml/2006/main" xmlns:r="{NS}/officeDocument/2006/relationships" xmlns:p="{NS}/presentationml/2006/main"'
DECL = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'


def shape(paragraphs, ph=None):
    """A shape with paragraphs, each a list of runs; `ph` makes it a placeholder of that type."""
    nv = f'<p:nvPr><p:ph type="{ph}"/></p:nvPr>' if ph else "<p:nvPr/>"
    body = "".join(
        "<a:p>" + "".join(f"<a:r><a:t>{run}</a:t></a:r>" for run in runs) + "</a:p>" for runs in paragraphs
    )
    return f'<p:sp><p:nvSpPr><p:cNvPr id="2" name="s"/><p:cNvSpPr/>{nv}</p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/>{body}</p:txBody></p:sp>'


def table(rows):
    """A table; a cell given as None continues the one before it (merged)."""
    trs = ""
    for row in rows:
        tcs = ""
        for cell in row:
            if cell is None:
                tcs += '<a:tc hMerge="1"><a:txBody><a:bodyPr/><a:p/></a:txBody></a:tc>'
            else:
                tcs += f"<a:tc><a:txBody><a:bodyPr/><a:p><a:r><a:t>{cell}</a:t></a:r></a:p></a:txBody></a:tc>"
        trs += f'<a:tr h="370840">{tcs}</a:tr>'
    return (
        '<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="4" name="t"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>'
        '<p:xfrm/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table">'
        f"<a:tbl><a:tblGrid/>{trs}</a:tbl></a:graphicData></a:graphic></p:graphicFrame>"
    )


def slide(shapes, hidden=False):
    show = ' show="0"' if hidden else ""
    return f'{DECL}<p:sld {P}{show}><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{"".join(shapes)}</p:spTree></p:cSld></p:sld>'


def notes(paragraphs):
    # A notes page holds the slide's image and number too; only the body placeholder is notes.
    return (
        f'{DECL}<p:notes {P}><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>'
        + shape([["Slide image"]], ph="sldImg")
        + shape(paragraphs, ph="body")
        + shape([["1"]], ph="sldNum")
        + "</p:spTree></p:cSld></p:notes>"
    )


def rels(*targets):
    body = "".join(f'<Relationship Id="rId{i}" Type="{t}" Target="{target}"/>' for i, (t, target) in enumerate(targets, 1))
    return f'{DECL}<Relationships xmlns="{NS}/package/2006/relationships">{body}</Relationships>'


REL = f"{NS}/officeDocument/2006/relationships"
opening = slide([
    shape([["Mobilisation plan"]], ph="ctrTitle"),
    shape([["Two days on site, then a written report."], ["Travel ", "&amp; hotel are booked by the team."]], ph="body"),
    '<p:grpSp><p:nvGrpSpPr><p:cNvPr id="5" name="g"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>'
    + shape([["Day one: interviews"]])
    + shape([["Day two: workshop"]])
    + "</p:grpSp>",
    shape([["7"]], ph="sldNum"),
])
costs = slide([
    shape([["Costs"]], ph="title"),
    table([["Item", "Cost"], ["Travel", "920"], ["Hotel | two nights", "960"], ["Total across both", None]]),
])
spare = slide([shape([["An idea set aside."]])], hidden=True)

parts = {
    "[Content_Types].xml": (
        f'{DECL}<Types xmlns="{NS}/package/2006/content-types">'
        '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
        '<Default Extension="xml" ContentType="application/xml"/>'
        '<Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>'
        + "".join(
            f'<Override PartName="/ppt/slides/slide{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>'
            for i in (1, 2, 3)
        )
        + '<Override PartName="/ppt/notesSlides/notesSlide1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml"/>'
        '<Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>'
        "</Types>"
    ),
    "_rels/.rels": rels(
        (f"{REL}/officeDocument", "ppt/presentation.xml"),
        (f"{NS}/package/2006/relationships/metadata/core-properties", "docProps/core.xml"),
    ),
    "docProps/core.xml": (
        f'{DECL}<cp:coreProperties xmlns:cp="{NS}/package/2006/metadata/core-properties" '
        'xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">'
        '<dcterms:modified xsi:type="dcterms:W3CDTF">2026-04-02T09:00:00Z</dcterms:modified></cp:coreProperties>'
    ),
    # The deck's order: slide2.xml, then slide1.xml, then slide3.xml.
    "ppt/presentation.xml": (
        f'{DECL}<p:presentation {P}><p:sldIdLst>'
        '<p:sldId id="256" r:id="rId2"/><p:sldId id="257" r:id="rId1"/><p:sldId id="258" r:id="rId3"/>'
        '</p:sldIdLst><p:sldSz cx="12192000" cy="6858000"/></p:presentation>'
    ),
    "ppt/_rels/presentation.xml.rels": rels(
        (f"{REL}/slide", "slides/slide1.xml"),
        (f"{REL}/slide", "slides/slide2.xml"),
        (f"{REL}/slide", "slides/slide3.xml"),
    ),
    "ppt/slides/slide1.xml": costs,
    "ppt/slides/slide2.xml": opening,
    "ppt/slides/slide3.xml": spare,
    "ppt/slides/_rels/slide2.xml.rels": rels((f"{REL}/notesSlide", "../notesSlides/notesSlide1.xml")),
    "ppt/notesSlides/notesSlide1.xml": notes([["Say the dates aloud."], ["Ask who books the room."]]),
}

out = Path("pptx")
out.mkdir(exist_ok=True)
with zipfile.ZipFile(out / "deck.pptx", "w", zipfile.ZIP_DEFLATED) as z:
    for name, text in parts.items():
        info = zipfile.ZipInfo(name, date_time=(2026, 4, 2, 9, 0, 0))
        info.compress_type = zipfile.ZIP_DEFLATED
        z.writestr(info, text)
