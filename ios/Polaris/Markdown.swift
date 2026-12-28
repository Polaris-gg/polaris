import Foundation
import SwiftUI
import UIKit

/// Markdown in blocks, as agents write it. What is within a line is left to Foundation.
enum Markdown {
    enum Block: Equatable {
        case heading(level: Int, text: String)
        case paragraph(String)
        case list([Item])
        case quote([Block])
        case code(language: String?, text: String)
        case table(header: [String], sides: [Side], rows: [[String]])
        case rule
    }

    struct Item: Equatable {
        var mark: Mark
        var blocks: [Block]
    }

    enum Mark: Equatable {
        case bullet
        case number(Int)
        case task(done: Bool)
    }

    enum Side: Equatable {
        case leading, center, trailing
    }

    /// The blocks of a text. What is not closed yet goes on to the end, so that a reply can be
    /// shown while it comes in.
    static func blocks(_ text: String) -> [Block] {
        let lines = text.utf8.split(separator: Byte.newline, omittingEmptySubsequences: false).map { (line: Substring.UTF8View) -> Substring in
            Substring(line.last == Byte.back ? line.dropLast() : line)
        }
        return parse(lines, depth: 0)
    }

    /// Whether a link may be opened: only what leads to a page or a letter.
    static func opens(_ link: URL) -> Bool {
        ["http", "https", "mailto"].contains(link.scheme?.lowercased() ?? "")
    }

    /// A line or paragraph with its styles: bold, code, links and so on.
    static func inline(_ text: String) -> AttributedString {
        let options = AttributedString.MarkdownParsingOptions(
            interpretedSyntax: .inlineOnlyPreservingWhitespace,
            failurePolicy: .returnPartiallyParsedIfPossible
        )
        guard var styled = try? AttributedString(markdown: text, options: options) else {
            return AttributedString(text)
        }
        for run in styled.runs {
            if let link = run.link, !opens(link) {
                styled[run.range].link = nil
            }
            if run.inlinePresentationIntent?.contains(.code) == true {
                styled[run.range].backgroundColor = Color.primary.opacity(0.08)
            }
        }
        return styled
    }

    // MARK: - The parser

    private enum Byte {
        static let newline = UInt8(ascii: "\n")
        static let back = UInt8(ascii: "\r")
        static let space = UInt8(ascii: " ")
        static let tab = UInt8(ascii: "\t")
        static let hash = UInt8(ascii: "#")
        static let quote = UInt8(ascii: ">")
        static let dash = UInt8(ascii: "-")
        static let star = UInt8(ascii: "*")
        static let plus = UInt8(ascii: "+")
        static let underscore = UInt8(ascii: "_")
        static let tick = UInt8(ascii: "`")
        static let tilde = UInt8(ascii: "~")
        static let pipe = UInt8(ascii: "|")
        static let escape = UInt8(ascii: "\\")
        static let dot = UInt8(ascii: ".")
        static let bracket = UInt8(ascii: ")")
        static let digits = UInt8(ascii: "0")...UInt8(ascii: "9")

        static func isBlank(_ byte: UInt8) -> Bool { byte == space || byte == tab }
    }

    /// Lists and quotes in each other further than this stay as they were written.
    private static let deepest = 8

    private static func parse(_ lines: [Substring], depth: Int) -> [Block] {
        var found: [Block] = []
        var words: [Substring] = []
        var at = 0

        func endParagraph() {
            guard !words.isEmpty else { return }
            found.append(.paragraph(words.joined(separator: "\n")))
            words = []
        }

        while at < lines.count {
            let line = lines[at]
            let text = bare(line)
            if text.isEmpty {
                endParagraph()
                at += 1
            } else if let fence = Fence(text) {
                endParagraph()
                let inset = indent(line)
                var code: [Substring] = []
                at += 1
                while at < lines.count, !fence.closes(bare(lines[at])) {
                    code.append(dropping(inset, from: lines[at]))
                    at += 1
                }
                at += 1
                found.append(.code(language: fence.language, text: code.joined(separator: "\n")))
            } else if let heading = Self.heading(text) {
                endParagraph()
                found.append(heading)
                at += 1
            } else if isRule(text) {
                endParagraph()
                found.append(.rule)
                at += 1
            } else if depth < deepest, unquoted(line) != nil {
                endParagraph()
                var inside: [Substring] = []
                while at < lines.count, let quoted = unquoted(lines[at]) {
                    inside.append(quoted)
                    at += 1
                }
                found.append(.quote(parse(inside, depth: depth + 1)))
            } else if depth < deepest, let marker = Marker(line), words.isEmpty || marker.interrupts {
                endParagraph()
                found.append(.list(items(lines, from: &at, like: marker, depth: depth)))
            } else if let table = Self.table(lines, from: &at) {
                endParagraph()
                found.append(table)
            } else {
                words.append(text)
                at += 1
            }
        }
        endParagraph()
        return found
    }

    /// Without the blanks at either end.
    private static func bare(_ line: Substring) -> Substring {
        let bytes = line.utf8
        guard let first = bytes.firstIndex(where: { !Byte.isBlank($0) }),
              let last = bytes.lastIndex(where: { !Byte.isBlank($0) })
        else { return "" }
        return Substring(bytes[first...last])
    }

    /// How far in a line stands, in columns.
    private static func indent(_ line: Substring) -> Int {
        var columns = 0
        for byte in line.utf8 {
            switch byte {
            case Byte.space: columns += 1
            case Byte.tab: columns += 4 - columns % 4
            default: return columns
            }
        }
        return columns
    }

    /// The line without so many columns of blanks at its start, or as many as there are.
    private static func dropping(_ columns: Int, from line: Substring) -> Substring {
        var left = columns
        let rest = line.utf8.drop { byte in
            guard left > 0, Byte.isBlank(byte) else { return false }
            left -= byte == Byte.tab ? 4 : 1
            return true
        }
        return Substring(rest)
    }

    /// The line that opens fenced code.
    private struct Fence {
        let mark: UInt8
        let count: Int
        let language: String?

        init?(_ text: Substring) {
            guard let first = text.utf8.first, first == Byte.tick || first == Byte.tilde else { return nil }
            let length = text.utf8.prefix { $0 == first }.count
            let info = text.utf8.dropFirst(length)
            guard length >= 3, first == Byte.tilde || !info.contains(Byte.tick) else { return nil }
            let name = Markdown.bare(Substring(info)).split(separator: " ").first
            mark = first
            count = length
            language = name.map { String($0) }
        }

        func closes(_ text: Substring) -> Bool {
            text.utf8.count >= count && text.utf8.allSatisfy { $0 == mark }
        }
    }

    private static func heading(_ text: Substring) -> Block? {
        let level = text.utf8.prefix { $0 == Byte.hash }.count
        let rest = text.utf8.dropFirst(level)
        guard (1...6).contains(level), rest.first.map(Byte.isBlank) ?? true else { return nil }
        return .heading(level: level, text: String(bare(Substring(rest))))
    }

    private static func isRule(_ text: Substring) -> Bool {
        guard let mark = text.utf8.first, mark == Byte.dash || mark == Byte.star || mark == Byte.underscore else { return false }
        var count = 0
        for byte in text.utf8 {
            if byte == mark {
                count += 1
            } else if !Byte.isBlank(byte) {
                return false
            }
        }
        return count >= 3
    }

    /// What a quoted line quotes.
    private static func unquoted(_ line: Substring) -> Substring? {
        let bytes = bare(line).utf8
        guard bytes.first == Byte.quote else { return nil }
        let rest = bytes.dropFirst()
        return Substring(rest.first == Byte.space ? rest.dropFirst() : rest)
    }

    /// What a list's item starts with.
    private struct Marker {
        /// How far in it stands, and how far in its words.
        let inset: Int
        let content: Int
        let mark: Mark
        let rest: Substring

        init?(_ line: Substring) {
            let text = Markdown.bare(line)
            guard let first = text.utf8.first, !Markdown.isRule(text) else { return nil }
            var width = 1
            var number: Int?
            if first != Byte.dash, first != Byte.star, first != Byte.plus {
                let digits = text.utf8.prefix { Byte.digits.contains($0) }
                let end = text.utf8.dropFirst(digits.count).first
                guard (1...9).contains(digits.count), end == Byte.dot || end == Byte.bracket else { return nil }
                number = Int(String(Substring(digits)))
                width = digits.count + 1
            }
            let after = Substring(text.utf8.dropFirst(width))
            guard after.utf8.first.map(Byte.isBlank) ?? true else { return nil }
            let words = Markdown.bare(after)
            let gap = Markdown.indent(after)
            inset = Markdown.indent(line)
            content = inset + width + (words.isEmpty || gap > 4 ? 1 : gap)

            let box = words.prefix(3)
            let label = words.dropFirst(3)
            if let number {
                mark = .number(number)
                rest = words
            } else if box == "[ ]" || box == "[x]" || box == "[X]", label.isEmpty || label.first == " " {
                mark = .task(done: box != "[ ]")
                rest = Markdown.bare(label)
            } else {
                mark = .bullet
                rest = words
            }
        }

        var number: Int? {
            if case let .number(number) = mark { number } else { nil }
        }

        /// Whether it can stand right below a paragraph: a line that starts with a year is no list.
        var interrupts: Bool {
            !rest.isEmpty && (number ?? 1) == 1
        }
    }

    private static func items(_ lines: [Substring], from at: inout Int, like first: Marker, depth: Int) -> [Item] {
        var items: [Item] = []
        while at < lines.count, let marker = Marker(lines[at]), (marker.number == nil) == (first.number == nil) {
            at += 1
            var inside = [marker.rest]
            var drop: Int?
            // What stands further in belongs to the item, also after blank lines.
            while let next = lines[at...].firstIndex(where: { !bare($0).isEmpty }) {
                let inset = indent(lines[next])
                guard inset >= marker.inset + 2 else { break }
                let columns = drop ?? min(marker.content, inset)
                drop = columns
                inside.append(contentsOf: repeatElement("", count: next - at))
                inside.append(dropping(columns, from: lines[next]))
                at = next + 1
            }
            var mark = marker.mark
            if let start = first.number {
                mark = .number(start + items.count)
            }
            items.append(Item(mark: mark, blocks: parse(inside, depth: depth + 1)))
            if let next = lines[at...].firstIndex(where: { !bare($0).isEmpty }), Marker(lines[next]) != nil {
                at = next
            }
        }
        return items
    }

    private static func table(_ lines: [Substring], from at: inout Int) -> Block? {
        guard at + 1 < lines.count, lines[at].utf8.contains(Byte.pipe), let sides = Self.sides(lines[at + 1]) else { return nil }
        let header = cells(lines[at])
        guard header.count == sides.count else { return nil }
        at += 2
        var rows: [[String]] = []
        while at < lines.count, lines[at].utf8.contains(Byte.pipe) {
            var row = Array(cells(lines[at]).prefix(header.count))
            row.append(contentsOf: repeatElement("", count: header.count - row.count))
            rows.append(row)
            at += 1
        }
        return .table(header: header, sides: sides, rows: rows)
    }

    /// The line below a table's header: to which side each column goes.
    private static func sides(_ line: Substring) -> [Side]? {
        var sides: [Side] = []
        for cell in cells(line) {
            let dashes = cell.drop { $0 == ":" }.prefix { $0 == "-" }
            let end = cell.drop { $0 == ":" }.dropFirst(dashes.count)
            guard !dashes.isEmpty, end.isEmpty || end == ":" else { return nil }
            switch (cell.hasPrefix(":"), end == ":") {
            case (true, true): sides.append(.center)
            case (false, true): sides.append(.trailing)
            default: sides.append(.leading)
            }
        }
        return sides.isEmpty ? nil : sides
    }

    private static func cells(_ line: Substring) -> [String] {
        var bytes = bare(line).utf8
        if bytes.first == Byte.pipe {
            bytes = bytes.dropFirst()
        }
        var cells: [String] = []
        var cell: [UInt8] = []
        var escaped = false
        for byte in bytes {
            if byte == Byte.pipe, !escaped {
                cells.append(words(cell))
                cell = []
            } else {
                if byte == Byte.pipe {
                    cell.removeLast()
                }
                cell.append(byte)
            }
            escaped = byte == Byte.escape && !escaped
        }
        // Nothing stands after the last line of a closed row.
        let last = words(cell)
        return last.isEmpty ? cells : cells + [last]
    }

    private static func words(_ bytes: [UInt8]) -> String {
        String(bare(Substring(String(decoding: bytes, as: UTF8.self))))
    }
}

// MARK: - Views

/// Keeps what was made of a text, as long as there is room.
@MainActor
private final class Kept<Value> {
    private final class Box {
        let value: Value

        init(_ value: Value) {
            self.value = value
        }
    }

    private let cache = NSCache<NSString, Box>()

    init(bytes: Int) {
        cache.totalCostLimit = bytes
    }

    func value(of text: String, make: (String) -> Value) -> Value {
        let key = text as NSString
        if let box = cache.object(forKey: key) {
            return box.value
        }
        let value = make(text)
        cache.setObject(Box(value), forKey: key, cost: text.utf8.count + 64)
        return value
    }
}

@MainActor private let parsed = Kept<[Markdown.Block]>(bytes: 4 << 20)
@MainActor private let styled = Kept<AttributedString>(bytes: 4 << 20)

/// A text in Markdown.
struct MarkdownText: View {
    let text: String

    init(_ text: String) {
        self.text = text
    }

    var body: some View {
        BlocksView(blocks: parsed.value(of: text, make: Markdown.blocks))
            .textSelection(.enabled)
            .tint(Look.green)
            .environment(\.openURL, OpenURLAction { link in
                Markdown.opens(link) ? .systemAction : .discarded
            })
    }
}

private struct BlocksView: View {
    let blocks: [Markdown.Block]

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ForEach(Array(blocks.enumerated()), id: \.offset) { block in
                BlockView(block: block.element)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct BlockView: View {
    let block: Markdown.Block

    var body: some View {
        switch block {
        case let .heading(level, text):
            Words(text: text)
                .font(size(of: level))
                .padding(.top, 4)
                .accessibilityAddTraits(.isHeader)
        case let .paragraph(text):
            Words(text: text)
        case let .list(items):
            VStack(alignment: .leading, spacing: 6) {
                ForEach(Array(items.enumerated()), id: \.offset) { item in
                    ItemView(item: item.element)
                }
            }
        case let .quote(blocks):
            BlocksView(blocks: blocks)
                .foregroundStyle(.secondary)
                .padding(.leading, 14)
                .overlay(alignment: .leading) {
                    Capsule().fill(Color.primary.opacity(0.2)).frame(width: 3)
                }
        case let .code(language, text):
            CodeView(language: language, text: text)
        case let .table(header, sides, rows):
            TableView(header: header, sides: sides, rows: rows)
        case .rule:
            Divider().padding(.vertical, 4)
        }
    }

    private func size(of level: Int) -> Font {
        switch level {
        case 1: .title2.weight(.bold)
        case 2: .title3.weight(.semibold)
        case 3: .headline
        default: .subheadline.weight(.semibold)
        }
    }
}

/// Words with their styles.
private struct Words: View {
    let text: String

    var body: some View {
        Text(styled.value(of: text, make: Markdown.inline))
            .fixedSize(horizontal: false, vertical: true)
    }
}

private struct ItemView: View {
    let item: Markdown.Item

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            mark.frame(minWidth: 18, alignment: .trailing)
            BlocksView(blocks: item.blocks)
        }
    }

    @ViewBuilder private var mark: some View {
        switch item.mark {
        case .bullet:
            Text(verbatim: "\u{2022}")
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
        case let .number(number):
            Text(verbatim: "\(number).")
                .monospacedDigit()
                .foregroundStyle(.secondary)
        case let .task(done):
            Image(systemName: done ? "checkmark.square.fill" : "square")
                .foregroundStyle(done ? Look.green : Color.secondary)
                .accessibilityLabel(done ? "Done" : "Not done")
        }
    }
}

private struct CodeView: View {
    let language: String?
    let text: String
    @State private var copied = false

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                Text(verbatim: language ?? "Code")
                    .font(.caption)
                    .foregroundStyle(.secondary)
                Spacer()
                Button {
                    UIPasteboard.general.string = text
                    copied = true
                } label: {
                    Image(systemName: copied ? "checkmark" : "doc.on.doc")
                        .font(.footnote)
                        .foregroundStyle(copied ? Look.green : Color.secondary)
                        .frame(width: 44, height: 44)
                        .contentShape(.rect)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(copied ? "Copied" : "Copy code")
            }
            .padding(.leading, 14)
            ScrollView(.horizontal) {
                Text(verbatim: text)
                    .font(.system(.footnote, design: .monospaced))
                    .fixedSize()
                    .padding(.horizontal, 14)
                    .padding(.bottom, 14)
            }
            .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
        }
        .background(Look.raised, in: .rect(cornerRadius: Look.corner))
        .overlay { RoundedRectangle(cornerRadius: Look.corner).strokeBorder(Look.line) }
        .task(id: copied) {
            guard copied else { return }
            try? await Task.sleep(for: .seconds(2))
            copied = false
        }
    }
}

/// Its columns are as wide as their words need, up to a limit, and can be moved sideways.
private struct TableView: View {
    let header: [String]
    let sides: [Markdown.Side]
    let rows: [[String]]
    @ScaledMetric(relativeTo: .subheadline) private var letter: CGFloat = 8.5

    var body: some View {
        let widths = self.widths
        ScrollView(.horizontal) {
            VStack(alignment: .leading, spacing: 0) {
                row(header, widths).fontWeight(.semibold)
                ForEach(Array(rows.enumerated()), id: \.offset) { cells in
                    Divider()
                    row(cells.element, widths)
                }
            }
            .font(.subheadline)
        }
        .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
        .background(Look.raised, in: .rect(cornerRadius: Look.corner))
        .clipShape(.rect(cornerRadius: Look.corner))
        .overlay { RoundedRectangle(cornerRadius: Look.corner).strokeBorder(Look.line) }
    }

    private var widths: [CGFloat] {
        header.indices.map { column in
            let longest = rows.reduce(header[column].count) { max($0, $1[column].count) }
            return CGFloat(min(max(longest, 3), 30)) * letter
        }
    }

    private func row(_ cells: [String], _ widths: [CGFloat]) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 0) {
            ForEach(Array(cells.enumerated()), id: \.offset) { cell in
                Words(text: cell.element)
                    .multilineTextAlignment(lines(sides[cell.offset]))
                    .frame(width: widths[cell.offset], alignment: place(sides[cell.offset]))
                    .padding(.horizontal, 12)
                    .padding(.vertical, 9)
            }
        }
    }

    private func lines(_ side: Markdown.Side) -> TextAlignment {
        switch side {
        case .leading: .leading
        case .center: .center
        case .trailing: .trailing
        }
    }

    private func place(_ side: Markdown.Side) -> Alignment {
        switch side {
        case .leading: .leading
        case .center: .center
        case .trailing: .trailing
        }
    }
}
