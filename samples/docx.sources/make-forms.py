"""Builds the slot finder's test files in ../docx/ from WordprocessingML parts written by hand, with the
standard library only. Every word in them is invented. From the samples folder:
    python3 docx.sources/make-forms.py

form.docx, a buyer's response form with one slot of each kind: a numbered question with empty paragraphs
after it and a word limit; a placeholder; a content control showing its placeholder; a label cell beside an
empty cell; a question alone in a one-column table, answered in the row below; a short label heading a
one-column table; a table whose empty body cells sit under their column headings. A guidance paragraph, a
filled sentence and a table of contents' entry are there too, and none of them is a slot.

template.docx, the person's own template: a title, a table of contents' entry and three numbered sections.
"""
import zipfile
from pathlib import Path

NS = "http://schemas.openxmlformats.org"
W = f'xmlns:w="{NS}/wordprocessingml/2006/main" xmlns:r="{NS}/officeDocument/2006/relationships"'
DECL = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
REL = f"{NS}/officeDocument/2006/relationships"
MAIN = "application/vnd.openxmlformats-officedocument.wordprocessingml"


def para(text="", style=None, num=None):
    ppr = ""
    if style or num:
        ppr = "<w:pPr>"
        if style:
            ppr += f'<w:pStyle w:val="{style}"/>'
        if num:
            ppr += f'<w:numPr><w:ilvl w:val="{num[1]}"/><w:numId w:val="{num[0]}"/></w:numPr>'
        ppr += "</w:pPr>"
    run = f'<w:r><w:t xml:space="preserve">{text}</w:t></w:r>' if text else ""
    return f"<w:p>{ppr}{run}</w:p>"


def cell(*paras):
    return "<w:tc>" + "".join(paras or (para(),)) + "</w:tc>"


def row(*cells):
    return "<w:tr>" + "".join(cells) + "</w:tr>"


def table(*rows):
    return "<w:tbl>" + "".join(rows) + "</w:tbl>"


def control(text, placeholder=True, alias="Company name"):
    shown = "<w:showingPlcHdr/>" if placeholder else ""
    return (
        f'<w:sdt><w:sdtPr><w:alias w:val="{alias}"/>{shown}</w:sdtPr>'
        f"<w:sdtContent>{para(text)}</w:sdtContent></w:sdt>"
    )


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


STYLES = (
    f"{DECL}<w:styles {W}>"
    '<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>'
    + style("Title", "Title")
    + style("Heading1", "heading 1", 0, (1, 0))
    + style("TOC1", "toc 1")
    + "</w:styles>"
)
NUMBERING = (
    f"{DECL}<w:numbering {W}>"
    '<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/>'
    '<w:lvlText w:val="%1"/></w:lvl></w:abstractNum>'
    '<w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/>'
    '<w:lvlText w:val="Q%1."/></w:lvl></w:abstractNum>'
    '<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>'
    '<w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>'
    "</w:numbering>"
)

FORM = "".join([
    para("Invitation to tender: grounds maintenance", "Title"),
    para("Contents 2", "TOC1"),
    para("Answer every question in English. Late responses are not read."),
    para("Describe how you will staff the contract (maximum 500 words).", num=(2, 0)),
    para(),
    para(),
    para("Name your account manager."),
    para("[Insert the account manager's name]"),
    para("Your registered company name:"),
    control("Click or tap here to enter text."),
    table(row(cell(para("VAT number")), cell())),
    para(),
    table(row(cell(para("What insurance do you hold?"))), row(cell())),
    para(),
    table(row(cell(para("Summary of social value"))), row(cell())),
    para(),
    table(
        row(cell(para("Site")), cell(para("Visits a year")), cell(para("Price"))),
        row(cell(para("Northfield Park")), cell(), cell()),
    ),
    para("We have maintained public grounds since 1998."),
])

TEMPLATE = "".join([
    para("Our proposal", "Title"),
    para("Contents", "Heading1"),
    para("Approach 2", "TOC1"),
    para("Approach", "Heading1"),
    para("How we will deliver the work."),
    para("Team", "Heading1"),
    para("Who will do it."),
    para("Price", "Heading1"),
])


def package(body):
    def rels(*items):
        inner = "".join(f'<Relationship Id="{i}" Type="{t}" Target="{target}"/>' for i, t, target in items)
        return f'{DECL}<Relationships xmlns="{NS}/package/2006/relationships">{inner}</Relationships>'

    return {
        "[Content_Types].xml": (
            f'{DECL}<Types xmlns="{NS}/package/2006/content-types">'
            '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>'
            '<Default Extension="xml" ContentType="application/xml"/>'
            f'<Override PartName="/word/document.xml" ContentType="{MAIN}.document.main+xml"/>'
            f'<Override PartName="/word/styles.xml" ContentType="{MAIN}.styles+xml"/>'
            f'<Override PartName="/word/numbering.xml" ContentType="{MAIN}.numbering+xml"/>'
            "</Types>"
        ),
        "_rels/.rels": rels(("rId1", f"{REL}/officeDocument", "word/document.xml")),
        "word/_rels/document.xml.rels": rels(
            ("rId1", f"{REL}/styles", "styles.xml"),
            ("rId2", f"{REL}/numbering", "numbering.xml"),
        ),
        "word/document.xml": f"{DECL}<w:document {W}><w:body>{body}<w:sectPr/></w:body></w:document>",
        "word/styles.xml": STYLES,
        "word/numbering.xml": NUMBERING,
    }


out = Path("docx")
out.mkdir(exist_ok=True)
for name, body in (("form.docx", FORM), ("template.docx", TEMPLATE)):
    with zipfile.ZipFile(out / name, "w", zipfile.ZIP_DEFLATED) as z:
        for part, text in package(body).items():
            info = zipfile.ZipInfo(part, date_time=(2026, 5, 1, 9, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            z.writestr(info, text)
