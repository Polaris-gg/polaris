import XCTest
@testable import Polaris

final class MarkdownTests: XCTestCase {
    private typealias Item = Markdown.Item

    func testHeadingsParagraphsAndRules() {
        let text = "# Title\nOne line\nand another\n\nNext\n\n---\n### Small\n#hashtag"
        XCTAssertEqual(Markdown.blocks(text), [
            .heading(level: 1, text: "Title"),
            .paragraph("One line\nand another"),
            .paragraph("Next"),
            .rule,
            .heading(level: 3, text: "Small"),
            .paragraph("#hashtag"),
        ])
    }

    func testFencedCodeKeepsItsLines() {
        let text = "Run this:\n```bash title\n  cargo test\n\n# not a heading\n```\nDone"
        XCTAssertEqual(Markdown.blocks(text), [
            .paragraph("Run this:"),
            .code(language: "bash", text: "  cargo test\n\n# not a heading"),
            .paragraph("Done"),
        ])
    }

    func testAnUnclosedFenceIsCodeToTheEnd() {
        XCTAssertEqual(Markdown.blocks("```swift\nlet a = 1\n- b"), [.code(language: "swift", text: "let a = 1\n- b")])
        XCTAssertEqual(Markdown.blocks("```"), [.code(language: nil, text: "")])
        // A longer fence goes on over a shorter one.
        XCTAssertEqual(Markdown.blocks("````\n```\na"), [.code(language: nil, text: "```\na")])
    }

    func testNestedLists() {
        let text = "- one\n  - two\n    1. three\n- four\n\n  more of four"
        XCTAssertEqual(Markdown.blocks(text), [.list([
            Item(mark: .bullet, blocks: [
                .paragraph("one"),
                .list([Item(mark: .bullet, blocks: [
                    .paragraph("two"),
                    .list([Item(mark: .number(1), blocks: [.paragraph("three")])]),
                ])]),
            ]),
            Item(mark: .bullet, blocks: [.paragraph("four"), .paragraph("more of four")]),
        ])])
    }

    func testNumbersCountOnFromTheFirst() {
        XCTAssertEqual(Markdown.blocks("3. a\n\n3. b\n   ```\n   c\n   ```"), [.list([
            Item(mark: .number(3), blocks: [.paragraph("a")]),
            Item(mark: .number(4), blocks: [.paragraph("b"), .code(language: nil, text: "c")]),
        ])])
    }

    func testAYearIsNoList() {
        XCTAssertEqual(Markdown.blocks("It was in\n2024. A good year"), [.paragraph("It was in\n2024. A good year")])
    }

    func testTasks() {
        XCTAssertEqual(Markdown.blocks("- [ ] open\n- [x] done\n* [link](https://a.b)"), [.list([
            Item(mark: .task(done: false), blocks: [.paragraph("open")]),
            Item(mark: .task(done: true), blocks: [.paragraph("done")]),
            Item(mark: .bullet, blocks: [.paragraph("[link](https://a.b)")]),
        ])])
    }

    func testQuotes() {
        XCTAssertEqual(Markdown.blocks("> a\n> - b\n>\n> > c\n\nd"), [
            .quote([
                .paragraph("a"),
                .list([Item(mark: .bullet, blocks: [.paragraph("b")])]),
                .quote([.paragraph("c")]),
            ]),
            .paragraph("d"),
        ])
    }

    func testTables() {
        let text = "| Name | Size | Note |\n|:--|--:|:-:|\n| a \\| b | 1 |\n| c | 2 | d | e |\n\nend"
        XCTAssertEqual(Markdown.blocks(text), [
            .table(
                header: ["Name", "Size", "Note"],
                sides: [.leading, .trailing, .center],
                rows: [["a | b", "1", ""], ["c", "2", "d"]]
            ),
            .paragraph("end"),
        ])
        // The line below the header is still coming in.
        XCTAssertEqual(Markdown.blocks("| a | b |\n|--"), [.paragraph("| a | b |\n|--")])
    }

    func testSignsAndEmojiSurvive() {
        let text = "a < b && c > d, Vec<String> & 👩‍👩‍👧 é"
        XCTAssertEqual(Markdown.blocks(text), [.paragraph(text)])
        XCTAssertEqual(Markdown.blocks("- 👍🏽 yes\r\n- <no>\r\n"), [.list([
            Item(mark: .bullet, blocks: [.paragraph("👍🏽 yes")]),
            Item(mark: .bullet, blocks: [.paragraph("<no>")]),
        ])])
        let plain = "1 < 2 & 3 > 2 👩‍👩‍👧"
        XCTAssertEqual(String(Markdown.inline(plain).characters), plain)
    }

    func testOnlyPagesAndLettersAreOpened() throws {
        for (link, opens) in [("https://a.b", true), ("HTTP://a.b", true), ("mailto:a@b.c", true), ("tel:1", false), ("file:///a", false), ("src/a.rs", false)] {
            let url = try XCTUnwrap(URL(string: link))
            XCTAssertEqual(Markdown.opens(url), opens, link)
        }
        let styled = Markdown.inline("[a](src/a.rs) [b](https://a.b)")
        XCTAssertEqual(styled.runs.compactMap { $0.link?.absoluteString }, ["https://a.b"])
    }

    func testLongTextsAreFast() {
        let text = String(repeating: "\n", count: 60_000) + "- a" + String(repeating: "\n", count: 60_000) + String(repeating: ">", count: 60_000)
        let start = Date()
        XCTAssertFalse(Markdown.blocks(text).isEmpty)
        // Work that grows with the square of the length would take minutes.
        XCTAssertLessThan(Date().timeIntervalSince(start), 10)
    }
}
