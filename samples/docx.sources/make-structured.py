"""Builds the Word reader's structure test file in ../docx/ from WordprocessingML parts written by hand, with
the standard library only. Every word in it is invented. From the samples folder:
    python3 docx.sources/make-structured.py

structured.docx: a title; headings numbered by their styles' list to three levels (1, 2.1, 2.1.1); a
lettered list with a roman sublevel, and a second list that starts again; bullets; a table with a "|"; a
footnote and an endnote; a header, and the same footer on two sections, so it reads once.
"""
import zipfile
from pathlib import Path

NS = "http://schemas.openxmlformats.org"
W = f'xmlns:w="{NS}/wordprocessingml/2006/main" xmlns:r="{NS}/officeDocument/2006/relationships"'
DECL = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
REL = f"{NS}/officeDocument/2006/relationships"


def para(text, style=None, num=None, extra=""):
    ppr = ""
    if style or num:
        ppr = "<w:pPr>"
        if style:
            ppr += f'<w:pStyle w:val="{style}"/>'
        if num:
            ppr += f'<w:numPr><w:ilvl w:val="{num[1]}"/><w:numId w:val="{num[0]}"/></w:numPr>'
        ppr += "</w:pPr>"
    return f'<w:p>{ppr}<w:r><w:t xml:space="preserve">{text}</w:t></w:r>{extra}</w:p>'


def cell(text):
    return f"<w:tc>{para(text)}</w:tc>"


def level(ilvl, fmt, text, start=1):
    return f'<w:lvl w:ilvl="{ilvl}"><w:start w:val="{start}"/><w:numFmt w:val="{fmt}"/><w:lvlText w:val="{text}"/></w:lvl>'


def style(sid, name, outline=None, num=None):
    ppr = ""
    if outline is not None or num:
        ppr = "<w:pPr>"
        if num:
            ppr += f'<w:numPr><w:ilvl w:val="{num[1]}"/><w:numId w:val="{num[0]}"/></w:numPr>'
        if outline is not None:
            ppr += f'<w:outlineLvl w:val="{outline}"/>'
        ppr += "</w:pPr>"
    return f'<w:style w:type="paragraph" w:styleId="{sid}"><w:name w:val="{name}"/><w:basedOn w:val="Normal"/>{ppr}</w:style>'


styles = (
    f"{DECL}<w:styles {W}>"
    '<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>'
    + style("Title", "Title")
    + style("Heading1", "heading 1", 0, (1, 0))
    + style("Heading2", "heading 2", 1, (1, 1))
    + style("Heading3", "heading 3", 2, (1, 2))
    + style("ListParagraph", "List Paragraph")
    + "</w:styles>"
)
numbering = (
    f"{DECL}<w:numbering {W}>"
    '<w:abstractNum w:abstractNumId="0">'
    + level(0, "decimal", "%1") + level(1, "decimal", "%1.%2") + level(2, "decimal", "%1.%2.%3")
    + '</w:abstractNum><w:abstractNum w:abstractNumId="1">'
    + level(0, "lowerLetter", "%1)") + level(1, "lowerRoman", "(%2)")
    + '</w:abstractNum><w:abstractNum w:abstractNumId="2">'
    + level(0, "bullet", "•")
    + "</w:abstractNum>"
    '<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>'
    '<w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>'
    '<w:num w:numId="3"><w:abstractNumId w:val="1"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="1"/></w:lvlOverride></w:num>'
    '<w:num w:numId="4"><w:abstractNumId w:val="2"/></w:num>'
    "</w:numbering>"
)
footnote_ref = '<w:r><w:footnoteReference w:id="2"/></w:r>'
endnote_ref = '<w:r><w:endnoteReference w:id="2"/></w:r>'
sect = (
    '<w:sectPr><w:headerReference w:type="default" r:id="rIdH1"/>'
    '<w:footerReference w:type="default" r:id="rIdF1"/></w:sectPr>'
)
body = "".join([
    para("Invitation to respond", "Title"),
    para("Introduction", "Heading1"),
    para("Answer every requirement in order.", extra=footnote_ref),
    para("Requirements", "Heading1"),
    para("Security", "Heading2"),
    para("Hosting", "Heading3"),
    para("The service is hosted in the UK.", "ListParagraph", (2, 0)),
    para("Backups are kept for 30 days.", "ListParagraph", (2, 0)),
    para("Restores are tested monthly.", "ListParagraph", (2, 1)),
    para("Access", "Heading3"),
    para("Staff sign in with two factors.", "ListParagraph", (3, 0)),
    para("Logs are kept for a year.", "ListParagraph", (4, 0), extra=endnote_ref),
    para("Pricing", "Heading2"),
    "<w:tbl><w:tr>" + cell("Item") + cell("Price") + "</w:tr><w:tr>" + cell("Hosting | support") + cell("1200")
    + "</w:tr></w:tbl>",
    para(""),
    f"<w:p><w:pPr>{sect}</w:pPr></w:p>",
    para("Contact", "Heading1"),
])
document = f"{DECL}<w:document {W}><w:body>{body}<w:sectPr><w:footerReference w:type=\"default\" r:id=\"rIdF2\"/></w:sectPr></w:body></w:document>"


def notes(kind, text):
    sep = f'<w:{kind} w:type="separator" w:id="0"><w:p><w:r><w:separator/></w:r></w:p></w:{kind}>'
    return f'{DECL}<w:{kind}s {W}>{sep}<w:{kind} w:id="2"><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:{kind}></w:{kind}s>'


def furniture(kind, text):
    return f"{DECL}<w:{kind} {W}><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:{kind}>"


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
        f'<Override PartName="/word/styles.xml" ContentType="{MAIN}.styles+xml"/>'
        f'<Override PartName="/word/numbering.xml" ContentType="{MAIN}.numbering+xml"/>'
        f'<Override PartName="/word/footnotes.xml" ContentType="{MAIN}.footnotes+xml"/>'
        f'<Override PartName="/word/endnotes.xml" ContentType="{MAIN}.endnotes+xml"/>'
        f'<Override PartName="/word/header1.xml" ContentType="{MAIN}.header+xml"/>'
        f'<Override PartName="/word/footer1.xml" ContentType="{MAIN}.footer+xml"/>'
        f'<Override PartName="/word/footer2.xml" ContentType="{MAIN}.footer+xml"/>'
        "</Types>"
    ),
    "_rels/.rels": rels(("rId1", f"{REL}/officeDocument", "word/document.xml")),
    "word/_rels/document.xml.rels": rels(
        ("rId1", f"{REL}/styles", "styles.xml"),
        ("rId2", f"{REL}/numbering", "numbering.xml"),
        ("rId3", f"{REL}/footnotes", "footnotes.xml"),
        ("rId4", f"{REL}/endnotes", "endnotes.xml"),
        ("rIdH1", f"{REL}/header", "header1.xml"),
        ("rIdF1", f"{REL}/footer", "footer1.xml"),
        ("rIdF2", f"{REL}/footer", "footer2.xml"),
    ),
    "word/document.xml": document,
    "word/styles.xml": styles,
    "word/numbering.xml": numbering,
    "word/footnotes.xml": notes("footnote", "Order matters for scoring."),
    "word/endnotes.xml": notes("endnote", "Retention follows the policy."),
    "word/header1.xml": furniture("hdr", "Invitation 7 of 2026"),
    "word/footer1.xml": furniture("ftr", "Commercial in confidence"),
    "word/footer2.xml": furniture("ftr", "Commercial in confidence"),
}

out = Path("docx")
out.mkdir(exist_ok=True)
with zipfile.ZipFile(out / "structured.docx", "w", zipfile.ZIP_DEFLATED) as z:
    for name, text in parts.items():
        info = zipfile.ZipInfo(name, date_time=(2026, 5, 1, 9, 0, 0))
        info.compress_type = zipfile.ZIP_DEFLATED
        z.writestr(info, text)
