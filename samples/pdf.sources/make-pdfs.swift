// Builds the PDF reader's test files in ../pdf/ with macOS's own Quartz, so the reader is tested on PDFs
// another engine wrote. Every word in them is invented. From the samples folder:
//   swift pdf.sources/make-pdfs.swift
import CoreGraphics
import CoreText
import Foundation
import ImageIO

let box = CGRect(x: 0, y: 0, width: 595, height: 842)  // A4, in points

enum Page {
    /// Lines of text, top down.
    case text([String])
    /// A grey block and no text layer, as a scanned page has.
    case scan
    /// Nothing painted at all.
    case blank
    /// A picture of lines of text and no text layer, as a scanner's page is: OCR reads it (S043). As a
    /// JPEG when `jpeg`, as most scanners write a page, else as plain samples.
    case picture([String], jpeg: Bool)
    /// A picture with no words in it: a page no OCR engine reads.
    case wordless
}

/// A page's picture at 150 dots an inch, grey: the lines drawn black on white, or a wordless ramp of greys.
func picture(_ lines: [String]?, jpeg: Bool, width w: Int = 1240, height h: Int = 1754) -> CGImage {
    guard
        let bitmap = CGContext(
            data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w,
            space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.none.rawValue)
    else { fatalError("bitmap") }
    bitmap.setFillColor(gray: 1, alpha: 1)
    bitmap.fill(CGRect(x: 0, y: 0, width: w, height: h))
    if let lines {
        let font = CTFontCreateWithName("Helvetica" as CFString, 34, nil)
        for (i, line) in lines.enumerated() {
            let text = NSAttributedString(
                string: line, attributes: [kCTFontAttributeName as NSAttributedString.Key: font])
            bitmap.textPosition = CGPoint(x: 150, y: CGFloat(h) - 194 - CGFloat(i) * 64)
            CTLineDraw(CTLineCreateWithAttributedString(text), bitmap)
        }
    } else {
        for band in 0..<8 {
            bitmap.setFillColor(gray: 0.2 + CGFloat(band) * 0.08, alpha: 1)
            bitmap.fill(CGRect(x: 150, y: 200 + band * 160, width: 940, height: 160))
        }
    }
    guard let image = bitmap.makeImage() else { fatalError("image") }
    guard jpeg else { return image }
    let data = NSMutableData()
    guard let to = CGImageDestinationCreateWithData(data, "public.jpeg" as CFString, 1, nil) else {
        fatalError("jpeg")
    }
    CGImageDestinationAddImage(
        to, image, [kCGImageDestinationLossyCompressionQuality: 0.8] as CFDictionary)
    guard CGImageDestinationFinalize(to), let provider = CGDataProvider(data: data),
        let read = CGImage(
            jpegDataProviderSource: provider, decode: nil, shouldInterpolate: false,
            intent: .defaultIntent)
    else { fatalError("jpeg") }
    return read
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
        case .picture(let lines, let jpeg):
            ctx.draw(picture(lines, jpeg: jpeg), in: box)
        case .wordless:
            ctx.draw(picture(nil, jpeg: false), in: box)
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
write("scanned.pdf", [
    .picture(["Site visit record", "The roof was inspected on 4 June 2024."], jpeg: false),
    .picture(["Findings", "Two slates were replaced and the gutter was cleared."], jpeg: true),
])
write("part-read.pdf", [
    .text(["Cover note", "The survey follows on the next page."]),
    .picture(["Survey", "The north wall is sound and needs no repair."], jpeg: true),
    .wordless,
])

// The picture the app's OCR reads once a session to check its engine answers (crates/ingest/src/ocr.rs).
if let to = CGImageDestinationCreateWithURL(
    URL(fileURLWithPath: "../crates/ingest/src/ocr/check.png") as CFURL, "public.png" as CFString, 1, nil)
{
    CGImageDestinationAddImage(
        to, picture(["The reader checks that it can read."], jpeg: false, width: 1000, height: 300), nil)
    CGImageDestinationFinalize(to)
}
