import CoreGraphics
import Foundation
import Testing
@testable import MirrorKit

@Suite struct SecretWordsTests {
    private func hidden(_ text: String, _ secrets: String...) -> String { hidden([text], secrets)[0] }

    private func hidden(_ texts: [String], _ secrets: [String]) -> [String] {
        var words = SecretWords()
        secrets.forEach { words.add($0) }
        let lines = texts.enumerated().map { TextLine(text: $1, box: CGRect(x: 0.1, y: 0.1 * Double($0), width: 0.2, height: 0.02)) }
        let result = words.hide(lines)
        #expect(result.map(\.box) == lines.map(\.box))
        return result.map(\.text)
    }

    @Test func aSecretShowsAsDotsHoweverItIsWritten() {
        #expect(hidden("hunter2-Zebra", "hunter2-Zebra") == "•••")
        #expect(hidden("Password: hunter2-Zebra, repeat it", "hunter2-Zebra") == "Password: •••, repeat it")
        #expect(hidden("HUNTER2-ZEBRA hunter2-zebra", "hunter2-Zebra") == "•••")
        #expect(hidden("Card 4111 1111 1111 1111 ok", "4111111111111111") == "Card ••• ok")
        #expect(hidden("１２３４５６", "123456") == "•••", "wide digits")
        #expect(hidden("密码：我的猫叫小花", "我的猫叫小花") == "密码：•••")
        #expect(hidden("STRAẞE 7", "Straße 7") == "•••")
    }

    /// A recognizer takes these for each other, and a password gives it no word to go by.
    @Test func aMisreadLetterDoesNotGiveItAway() {
        #expect(hidden("hunterz-ZeBra", "hunter2-Zebra") == "•••")
        #expect(hidden("0penSe5ame|", "OpenSesameI") == "•••")
    }

    @Test func aPartOfALongOneIsHiddenToo() {
        #expect(hidden(["correct horse", "battery staple"], ["correct horse battery staple"]) == ["•••", "•••"], "two lines of a field")
        #expect(hidden("Password: hunter2-Ze…", "hunter2-Zebra") == "Password: •••…", "a field that is too narrow")
        #expect(hidden("The end", "the category") == "The end", "too short to tell")
    }

    /// In Chinese there is no space after a colon, and a cursor is read as a letter like any other.
    @Test func aPartIsFoundRightNextToALabelABracketOrTheCursor() {
        for (seen, shown) in [
            ("密码：hunter2-Ze…", "密码：•••…"), ("Password:hunter2-Ze…", "Password:•••…"), ("(hunter2-Ze…)", "(•••…)"),
            ("“hunter2-Ze…”", "“•••…”"), ("【hunter2-Ze...", "【•••..."), ("ter2-Zebra|", "•••|"), ("密码=hunter2-Ze", "密码=•••"),
            ("密码，ter2-Zebra", "密码，•••"), ("密码•hunter2-Ze", "密码••••"),
        ] { #expect(hidden(seen, "hunter2-Zebra") == shown) }
        #expect(hidden("码:a:bc:de…", "a:bc:defg") == "码:•••…", "they may be a part of it too")
        #expect(hidden("me@example.com", "john.doe@example.com") == "me@example.com", "an address is one word")
        #expect(hidden("Zebra: on", "hunter2-Zebra") == "•••: on")
        #expect(hidden("Ze: on", "hunter2-Zebra") == "Ze: on", "too short to tell")
    }

    /// What the recognizer of macOS makes of “…”, before the text as well as behind it.
    @Test(arguments: ["...", "..", ".", "….", " ...", "…"]) func theDotsOfAPartAreNoLetters(_ dots: String) {
        #expect(hidden("Password: hunter2-Ze\(dots)", "hunter2-Zebra") == "Password: •••\(dots)")
        #expect(hidden("\(dots)ter2-Zebra", "hunter2-Zebra") == "\(dots)•••")
        #expect(hidden("我的猫叫小\(dots)", "我的猫叫小花") == "•••\(dots)")
    }

    @Test func aDotInsideAWordIsALetter() {
        #expect(hidden("Mail: john.doe@example.com", "john.doe@example.com") == "Mail: •••")
        #expect(hidden("Mail: john.doe@ex...", "john.doe@example.com") == "Mail: •••...")
        #expect(hidden("www.example.com", "john.doe@example.com") == "www.example.com", "not a part of it")
        #expect(hidden("say wait..what9 now", "wait..what9") == "say ••• now")
        #expect(hidden("wait..wh...", "wait..what9") == "•••...")
        #expect(hidden("It is hunter2.", "hunter2.") == "It is •••")
    }

    @Test func everyLineOfALongTextCounts() {
        #expect(hidden(["first line", "x: second line!"], ["first line\nsecond line"]) == ["•••", "x: •••!"])
    }

    /// A private key, or the words of a wallet.
    @Test(arguments: [20, 31, 60]) func aLongTextCountsAsOne(_ count: Int) {
        let lines = (0..<count).map { "Line\($0 * 7919)x\($0 * 104_729)kQ" }
        let seen = hidden(["Password: hunter2-Zebra"] + lines, ["hunter2-Zebra", lines.joined(separator: "\n")])
        #expect(seen == ["Password: •••"] + lines.map { _ in "•••" })
    }

    /// One or two letters are inside many words by chance.
    @Test func aShortOneIsHiddenOnlyWhereItStandsAlone() {
        #expect(hidden("12 of 1234, 12", "12") == "••• of 1234, •••")
        #expect(hidden("Pin: 7", "7") == "Pin: •••")
        #expect(hidden("小花的猫", "小花") == "•••的猫", "two are a whole name in Chinese")
        #expect(hidden("a1234b", "123") == "a•••4b")
    }

    @Test func aCodeWithABoxForEachDigit() {
        #expect(hidden(["Code", "4", "8", "2", "9"], ["4829"]) == ["Code", "•••", "•••", "•••", "•••"])
        #expect(hidden(["Code", "4", "8", "2", "7"], ["4829"]) == ["Code", "4", "8", "2", "7"])
    }

    @Test func everythingElseStays() {
        #expect(hidden("Bluetooth  on", "hunter2") == "Bluetooth  on")
        #expect(hidden("Bluetooth", "", " \n") == "Bluetooth")
        #expect(hidden("", "hunter2") == "")
        #expect(hidden("hunter2 and Zebra9", "hunter2", "Zebra9") == "••• and •••")
        #expect(hidden("hunter2hunter2", "hunter2") == "•••")
    }

    @Test func onlyTheLastOnesAreKept() {
        var words = SecretWords()
        (0..<40).forEach { words.add("secret-\($0)-word") }
        #expect(words.hide("secret-0-word") == "secret-0-word")
        #expect(words.hide("secret-39-word") == "•••")
    }
}
