import Foundation

/// Texts that an agent typed with `secret`, to be hidden in the words that are recognized in a picture. In the controls the
/// helper hides them, by the same rules: see typing/secret.rs. Only in memory.
struct SecretWords: Sendable {
    private static let hidden = "•••"
    private static let kept = 32
    /// Fewer letters may be a part of a long secret by chance.
    private static let shortestPart = 4

    /// For each text: all of it, and each of its lines, which a field may show alone.
    private var all: [[[String]]] = []

    mutating func add(_ text: String) {
        let lines = text.split(whereSeparator: \.isNewline).map { Letters(String($0)).plain }.filter { !Self.isShort($0) }
        let forms = [Letters(text).plain] + lines
        guard forms != [[]] else { return }
        all.removeAll { $0 == forms }
        all = (all + [forms]).suffix(Self.kept)
    }

    /// In reading order, because a code may have a box for each of its digits.
    func hide(_ lines: [TextLine]) -> [TextLine] {
        guard !all.isEmpty else { return lines }
        let letters = lines.map { Letters($0.text).plain }
        let code = letters.filter { $0.count == 1 }.flatMap { $0 }
        let isCode = all.joined().contains { !Self.isShort($0) && !Self.places(of: $0, in: code).isEmpty }
        return zip(lines, letters).map { line, letters in
            TextLine(text: isCode && letters.count == 1 ? Self.hidden : hide(line.text), box: line.box)
        }
    }

    func hide(_ text: String) -> String {
        let letters = Letters(text)
        let places = all.joined().flatMap { Self.places(of: $0, in: letters, text) + Self.parts(of: $0, in: letters) }
        let isHidden = places.reduce(into: Set<Int>()) { $0.formUnion($1) }
        guard !isHidden.isEmpty else { return text }
        var (rest, from) = ("", text.startIndex)
        for (letter, place) in letters.places.enumerated() where isHidden.contains(letter) {
            if !isHidden.contains(letter - 1) { rest += text[from..<place] + Self.hidden }
            from = text.index(after: place)
        }
        return rest + text[from...]
    }

    // MARK: Where they are

    /// One or two letters or digits are inside many words by chance. In Chinese, two are a whole name.
    private static func isShort(_ secret: [String]) -> Bool { secret.count < 3 && secret.joined().allSatisfy(\.isASCII) }

    private static func places(of secret: [String], in letters: Letters, _ text: String) -> [Range<Int>] {
        let places = places(of: secret, in: letters.plain)
        return isShort(secret) ? places.filter { letters.standAlone($0, in: text) } : places
    }

    /// A field that is too narrow cuts it off, and a wide one shows it in several lines.
    private static func parts(of secret: [String], in letters: Letters) -> [Range<Int>] {
        letters.words.indices.compactMap { first in
            let runs = letters.words[first...].lazy.map { letters.words[first].lowerBound..<$0.upperBound }
                .prefix { !places(of: Array(letters.plain[$0]), in: secret).isEmpty }
            return runs.last { $0.count >= shortestPart }
        }
    }

    private static func places(of some: [String], in all: [String]) -> [Range<Int>] {
        guard !some.isEmpty, some.count <= all.count else { return [] }
        return (0...all.count - some.count).map { $0..<$0 + some.count }.filter { all[$0].elementsEqual(some) }
    }
}

/// The letters of a text as they are compared: without spaces, and however they are written.
private struct Letters {
    /// What a recognizer takes for each other. Nothing in a password tells it which one is right.
    private static let alike = ["0": "o", "1": "l", "i": "l", "|": "l", "2": "z", "5": "s", "8": "b"]

    private(set) var plain: [String] = []
    /// Of each in the text.
    private(set) var places: [String.Index] = []
    /// Where a part of something can begin and end: what has no space in it, without the dots that stand for what was cut
    /// off. A mark that may stand next to it, such as a colon or a cursor, is one by itself.
    private(set) var words: [Range<Int>] = []

    init(_ text: String) {
        var isInWord = false
        for place in text.indices {
            guard !Self.isGap(text[place]) else { isInWord = false; continue }
            plain.append(Self.plain(text[place]))
            places.append(place)
            guard !Self.isCut(place, in: text) else { isInWord = false; continue }
            let isMark = Self.isMark(text[place])
            let start = isInWord && !isMark ? words.removeLast().lowerBound : plain.count - 1
            words.append(start..<plain.count)
            isInWord = !isMark
        }
    }

    private static func isGap(_ letter: Character) -> Bool { letter.isWhitespace || letter == "…" }

    /// Not one that holds a name or an address together, or every address of the same company would be a part of it.
    private static func isMark(_ letter: Character) -> Bool {
        (letter.isPunctuation || letter.isSymbol) && !".@-_/'’".contains(letter)
    }

    /// A recognizer reads “…” as one, two or three dots. A single one between two letters belongs to the word.
    private static func isCut(_ place: String.Index, in text: String) -> Bool {
        guard text[place] == "." else { return false }
        let neighbours = [text[..<place].last, text[text.index(after: place)...].first]
        return neighbours.contains { $0.map { $0 == "." || isGap($0) } ?? true }
    }

    private static func plain(_ letter: Character) -> String {
        let folded = String(letter).folding(options: [.caseInsensitive, .widthInsensitive, .diacriticInsensitive], locale: nil)
        return alike[folded] ?? folded
    }

    func standAlone(_ letters: Range<Int>, in text: String) -> Bool {
        let (first, end) = (places[letters.lowerBound], text.index(after: places[letters.upperBound - 1]))
        let neighbours = [text[..<first].last, text[end...].first]
        return !neighbours.contains { $0.map { $0.isASCII && ($0.isLetter || $0.isNumber) } == true }
    }
}
