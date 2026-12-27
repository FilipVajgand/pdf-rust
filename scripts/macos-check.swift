// Compares PDFs in macOS's own engine. Reads "original<tab>copy" lines and reports any copy whose
// page count, page sizes, text or look differs.
//   swiftc -O scripts/macos-check.swift -o /tmp/macos-check && /tmp/macos-check list.tsv
import Foundation
import PDFKit

func picture(_ page: PDFPage) -> [UInt8] {
    let box = page.bounds(for: .cropBox)
    let turned = page.rotation % 180 != 0
    let size = turned ? CGSize(width: box.height, height: box.width) : box.size
    let (w, h) = (max(1, min(2000, Int(size.width))), max(1, min(2000, Int(size.height))))
    var pixels = [UInt8](repeating: 255, count: w * h * 4)
    let space = CGColorSpace(name: CGColorSpace.sRGB)!
    pixels.withUnsafeMutableBytes { p in
        let c = CGContext(data: p.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
                          space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
        page.draw(with: .cropBox, to: c)
    }
    return pixels
}

let lines = try! String(contentsOfFile: CommandLine.arguments[1], encoding: .utf8).split(separator: "\n")
let lock = NSLock()
var problems: [String] = [], pages = 0
DispatchQueue.concurrentPerform(iterations: lines.count) { i in
    let f = lines[i].split(separator: "\t").map(String.init)
    var found: [String] = [], count = 0
    if let a = PDFDocument(url: URL(fileURLWithPath: f[0])), let b = PDFDocument(url: URL(fileURLWithPath: f[1])) {
        if a.pageCount != b.pageCount { found.append("\(a.pageCount) pages became \(b.pageCount)") }
        count = min(a.pageCount, b.pageCount, 12)
        for n in 0..<count {
            let (p, q) = (a.page(at: n)!, b.page(at: n)!)
            if p.bounds(for: .cropBox) != q.bounds(for: .cropBox) || p.rotation != q.rotation { found.append("page \(n + 1): size") }
            if p.string != q.string { found.append("page \(n + 1): text") }
            let (x, y) = (picture(p), picture(q))
            if x.count == y.count {
                let off = zip(x, y).reduce(0) { max($0, abs(Int($1.0) - Int($1.1))) }
                if off > 2 { found.append("page \(n + 1): look, off by \(off)") }
            }
        }
    } else { found.append("doesn't open") }
    lock.lock(); pages += count; if !found.isEmpty { problems.append("\(f[0])\n    " + found.joined(separator: "\n    ")) }; lock.unlock()
}
print("\(lines.count) files, \(pages) pages compared, \(problems.count) files with differences")
problems.sorted().forEach { print($0) }
