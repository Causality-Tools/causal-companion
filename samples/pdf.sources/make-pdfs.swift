// Builds the PDF reader's test files in ../pdf/ with macOS's own Quartz, so the reader is tested on PDFs
// another engine wrote. Every word in them is invented. From the samples folder:
//   swift pdf.sources/make-pdfs.swift
import CoreGraphics
import CoreText
import Foundation

let box = CGRect(x: 0, y: 0, width: 595, height: 842)  // A4, in points

enum Page {
    /// Lines of text, top down.
    case text([String])
    /// A grey block and no text layer, as a scanned page has.
    case scan
    /// Nothing painted at all.
    case blank
}

func write(_ name: String, _ pages: [Page], password: String? = nil) {
    let url = URL(fileURLWithPath: "pdf/\(name)") as CFURL
    var info: [CFString: Any] = [kCGPDFContextCreator: "Causal Companion samples"]
    if let password {
        info[kCGPDFContextUserPassword] = password
        info[kCGPDFContextOwnerPassword] = password
    }
    var media = box
    guard let ctx = CGContext(url, mediaBox: &media, info as CFDictionary) else { fatalError(name) }
    let font = CTFontCreateWithName("Helvetica" as CFString, 12, nil)
    for page in pages {
        ctx.beginPDFPage(nil)
        switch page {
        case .text(let lines):
            for (i, line) in lines.enumerated() {
                let text = NSAttributedString(
                    string: line, attributes: [kCTFontAttributeName as NSAttributedString.Key: font])
                ctx.textPosition = CGPoint(x: 72, y: 770 - CGFloat(i) * 20)
                CTLineDraw(CTLineCreateWithAttributedString(text), ctx)
            }
        case .scan:
            ctx.setFillColor(gray: 0.6, alpha: 1)
            ctx.fill(CGRect(x: 60, y: 120, width: 475, height: 600))
        case .blank:
            break
        }
        ctx.endPDFPage()
    }
    ctx.closePDF()
}

try? FileManager.default.createDirectory(atPath: "pdf", withIntermediateDirectories: true)
write("terms.pdf", [
    .text(["Planning notes", "1.1 The new tool is due by 30 July 2021."]),
    .text(["2. Budget", "2.1 The budget is 40,000 pounds, travel included."]),
    .text(["3. Timeline", "3.1 The review closes on 12 March 2026."]),
])
write("locked.pdf", [.text(["Price list", "The day rate is 950 pounds."])], password: "secret")
write("scan.pdf", [.scan, .scan])
write("part-scan.pdf", [.text(["Signed statement", "The undersigned agrees to the terms."]), .scan, .blank])
