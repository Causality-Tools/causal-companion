"""Builds the public document set's Word files from WordprocessingML parts written by hand, with the standard
library only. Every name and word in them is invented. From the samples folder:
    python3 bid-folder.sources/make-bid-documents.py

bid-folder/03-clarifications.docx, the buyer's answers to the questions bidders asked: one changes the date the
terms of reference set, one says the archive may not leave the museum.

document-set/response-form.docx, the buyer's response form: five numbered questions, each with its word limit
and two empty paragraphs to answer in, and a table of two labels beside empty cells.

document-set/draft-contract.docx, the buyer's draft contract: a title and seven paragraphs, no table and no
empty paragraph, so that its completion clause, clause 4, is paragraph 6 counting the title as 1.
"""
import zipfile
from pathlib import Path

NS = "http://schemas.openxmlformats.org"
W = f'xmlns:w="{NS}/wordprocessingml/2006/main" xmlns:r="{NS}/officeDocument/2006/relationships"'
DECL = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
REL = f"{NS}/officeDocument/2006/relationships"
MAIN = "application/vnd.openxmlformats-officedocument.wordprocessingml"


def esc(text):
    return text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def para(text="", style=None, num=None):
    ppr = ""
    if style or num:
        ppr = "<w:pPr>"
        if style:
            ppr += f'<w:pStyle w:val="{style}"/>'
        if num:
            ppr += f'<w:numPr><w:ilvl w:val="{num[1]}"/><w:numId w:val="{num[0]}"/></w:numPr>'
        ppr += "</w:pPr>"
    run = f'<w:r><w:t xml:space="preserve">{esc(text)}</w:t></w:r>' if text else ""
    return f"<w:p>{ppr}{run}</w:p>"


def cell(*paras):
    return "<w:tc>" + "".join(paras or (para(),)) + "</w:tc>"


def row(*cells):
    return "<w:tr>" + "".join(cells) + "</w:tr>"


def table(*rows):
    return "<w:tbl>" + "".join(rows) + "</w:tbl>"


STYLES = (
    f"{DECL}<w:styles {W}>"
    '<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>'
    '<w:style w:type="paragraph" w:styleId="Title"><w:name w:val="Title"/><w:basedOn w:val="Normal"/></w:style>'
    "</w:styles>"
)
NUMBERING = (
    f"{DECL}<w:numbering {W}>"
    '<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/>'
    '<w:lvlText w:val="Q%1."/></w:lvl></w:abstractNum>'
    '<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>'
    "</w:numbering>"
)

CLARIFICATIONS = "".join([
    para("Digitising the Keepers' Archive: answers to questions", "Title"),
    para("Saltmere Heritage Trust. Issued on Wednesday 27 May 2026 to everyone who asked for the terms of reference."),
    para("Question 1. May the logbooks be taken off site to be photographed?"),
    para("Answer. No. The logbooks must not leave the museum. The Trust will provide a room in the museum's library "
         "for the work, with a large table, power and a door that locks."),
    para("Question 2. Can the completion date be moved, as photographing on site will take longer?"),
    para("Answer. Yes. The work is now to be complete by Friday 15 January 2027, not 30 November 2026. "
         "The timetable asked for in requirement 4 should show the new date."),
    para("Question 3. What resolution does the Trust expect for the glass plates?"),
    para("Answer. The glass plates are to be captured at no less than 600 pixels per inch at their original size."),
    para("Question 4. Must the glass plates stay in the museum too?"),
    para("Answer. Yes. Nothing in the archive may leave the museum."),
])

QUESTIONS = [
    "Describe how you will handle and photograph the glass plate negatives, including those that are cracked "
    "(maximum 500 words).",
    "State the resolution and the file formats you will deliver (maximum 100 words).",
    "Name the person who will lead the work and summarise their experience of similar archives "
    "(maximum 200 words).",
    "Give a timetable for the work, showing how it will be complete by the date the Trust has set "
    "(maximum 250 words).",
    "Describe how you will protect the personal data that the logbooks hold about keepers and their families "
    "(maximum 300 words).",
]

FORM = "".join(
    [
        para("Response form: digitising the Keepers' Archive", "Title"),
        para("Answer each question in the space below it, within its word limit. The Trust does not read past a limit."),
    ]
    + [para(q, num=(1, 0)) + para() + para() for q in QUESTIONS]
    + [
        table(
            row(cell(para("Public liability insurance held")), cell()),
            row(cell(para("Fixed price, excluding VAT")), cell()),
        ),
        para(),
    ]
)

CONTRACT = "".join([
    para("Draft contract: digitising the Keepers' Archive", "Title"),
    para("This contract is between Saltmere Heritage Trust (the Trust) and the Contractor named in Schedule 1."),
    para("1. The Services. The Contractor shall photograph and catalogue the Keepers' Archive as the terms of "
         "reference of 4 May 2026 describe."),
    para("2. Price. The Trust shall pay the Contractor the fixed price stated in Schedule 1, excluding VAT."),
    para("3. Payment. The Trust shall pay within 30 days of receiving the Contractor's request for payment."),
    para("4. Completion. The Contractor shall complete the Services by Monday 30 November 2026, working at its own "
         "premises."),
    para("5. Care of the archive. The Contractor shall handle every item of the archive with the care its condition "
         "needs, and shall tell the Trust of any damage within one working day."),
    para("6. Personal data. The Contractor shall keep any personal data in the archive confidential and use it only "
         "to perform the Services."),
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


for path, body in (
    ("bid-folder/03-clarifications.docx", CLARIFICATIONS),
    ("document-set/response-form.docx", FORM),
    ("document-set/draft-contract.docx", CONTRACT),
):
    out = Path(path)
    out.parent.mkdir(exist_ok=True)
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for part, text in package(body).items():
            info = zipfile.ZipInfo(part, date_time=(2026, 5, 1, 9, 0, 0))
            info.compress_type = zipfile.ZIP_DEFLATED
            z.writestr(info, text)
