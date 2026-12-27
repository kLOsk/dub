//
//  ReleaseNotes.swift
//  Dub
//
//  A release's notes (docs/releases/*.md) as the update page shows them:
//  headings, points and paragraphs. The part on how to download and open
//  Dub is left out, since the page does that.
//

import Foundation

enum ReleaseNotes {
    struct Piece: Equatable {
        enum Kind: Equatable {
            case heading
            case point(depth: Int)
            case text
        }

        let kind: Kind
        var text: String

        /// Bold, links and code inside the line.
        var styled: AttributedString {
            (try? AttributedString(
                markdown: text, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)))
                ?? AttributedString(text)
        }
    }

    static func pieces(_ markdown: String) -> [Piece] {
        var pieces: [Piece] = []
        // The files wrap their lines; a line without a mark of its own
        // belongs to the one above it.
        var open = false
        var skipping = false
        for raw in markdown.split(whereSeparator: \.isNewline, keepingEmpty: true) {
            var line = raw.trimmingCharacters(in: .whitespaces)
            while line.hasPrefix(">") {
                line = String(line.dropFirst()).trimmingCharacters(in: .whitespaces)
            }
            if line.hasPrefix("#") {
                open = false
                let level = line.prefix { $0 == "#" }.count
                let title = line.dropFirst(level).trimmingCharacters(in: .whitespaces)
                if level <= 2 { skipping = title == "Download" }
                // The first heading is the version, which the page says.
                if level > 1, !skipping { pieces.append(Piece(kind: .heading, text: title)) }
            } else if skipping {
                continue
            } else if line.isEmpty {
                open = false
            } else if line.hasPrefix("- ") || line.hasPrefix("* ") {
                let depth = raw.prefix { $0 == " " }.count / 2
                pieces.append(Piece(
                    kind: .point(depth: depth),
                    text: line.dropFirst(2).trimmingCharacters(in: .whitespaces)))
                open = true
            } else if open, let last = pieces.indices.last {
                pieces[last].text += " " + line
            } else {
                pieces.append(Piece(kind: .text, text: line))
                open = true
            }
        }
        return pieces
    }
}

private extension String {
    func split(whereSeparator isSeparator: (Character) -> Bool, keepingEmpty: Bool) -> [Substring] {
        split(omittingEmptySubsequences: !keepingEmpty, whereSeparator: isSeparator)
    }
}
