// Prints what ControlTree.swift sends for a screen with known contents, and what AgentRoutes.swift does on a pretended
// phone. With `serve` it is a Runner instead, on such a phone. Run by ios_control_tree.rs.
import Network
import XCTest

/// The real one is in a file that needs UIKit.
enum RunnerRouteError: Error {
    case invalidArguments(String)
}

final class Element: NSObject, XCUIElementSnapshot {
    let elementType: XCUIElement.ElementType
    let label: String
    let identifier: String
    let frame: CGRect
    let isEnabled: Bool
    let isSelected: Bool
    let children: [XCUIElementSnapshot]
    let placeholderValue: String?
    /// XCTest has it too, but does not declare it.
    @objc let hasKeyboardFocus: Bool
    /// These two as well. A snapshot has only the beginning of a long text until it knows where to get the rest.
    @objc let isTruncatedValue: Bool
    @objc func setDataSource(_ source: Any?) { hasSource = source != nil }
    private var hasSource = false
    private let content: Any?
    var value: Any? {
        isTruncatedValue && !hasSource ? (content as? String).map { String($0.prefix(Self.most)) } : content
    }
    private static let most = 512

    let title = ""
    let hasFocus = false
    let horizontalSizeClass = XCUIElement.SizeClass.unspecified
    let verticalSizeClass = XCUIElement.SizeClass.unspecified
    let dictionaryRepresentation: [XCUIElement.AttributeName: Any] = [:]

    init(
        _ type: XCUIElement.ElementType, _ label: String = "", id: String = "", value: Any? = nil,
        frame: CGRect = CGRect(x: 1, y: 2, width: 30, height: 40), enabled: Bool = true, selected: Bool = false,
        placeholder: String? = nil, focused: Bool = false, children: [Element] = []
    ) {
        elementType = type
        self.label = label
        identifier = id
        content = value
        isTruncatedValue = ((value as? String)?.count ?? 0) > Self.most
        self.frame = frame
        isEnabled = enabled
        isSelected = selected
        placeholderValue = placeholder
        hasKeyboardFocus = focused
        self.children = children
    }
}

func nested(_ depth: Int) -> Element {
    (0..<depth).reduce(Element(.button, "innermost")) { inner, _ in Element(.other, children: [inner]) }
}

/// An app has cut its text in the middle of an emoji.
let cut = NSString(characters: [0x41, 0xD83D], length: 2) as String

/// Tells how often it has been read, for example to write it as JSON.
final class Counted: NSArray {
    private var reads = 0
    override var count: Int { 1 }
    override func object(at _: Int) -> Any {
        reads += 1
        return reads
    }
}

/// Only this Mac needs to get to it.
enum NWParameters {
    static var tcp: Network.NWParameters {
        let parameters = Network.NWParameters.tcp
        parameters.requiredInterfaceType = .loopback
        return parameters
    }
}

/// The real one needs UIKit.
final class H264Encoder {
    var onFrame: ((Data) -> Void)?
    func start() {}
    func stop() {}
    func requestKeyframe() {}
}

/// The real one needs UIKit. A person uses this phone while it types.
final class GestureRouter: PretendedPhone {
    /// XCTest types no faster.
    private static let lettersPerSecond = 60.0
    /// The one that the server made.
    static var only: GestureRouter!
    private let lock = NSLock()
    private var readingTakes: TimeInterval = 0

    init(token _: String) {
        super.init([.init(label: "Comment"), .init(label: "Chat")], focused: 0)
        Self.only = self
    }

    func handle(method: String, params: [String: Any]) throws -> Any {
        if method == "/runner/halfAnEmoji" { return cut }
        if method == "/runner/counted" {
            let once = try JSONSerialization.data(withJSONObject: Counted())
            return ["sent": Counted(), "written once": try JSONSerialization.jsonObject(with: once)]
        }
        guard method == "/runner/getUITree" else { throw RunnerRouteError.invalidArguments(method) }
        return ControlTree.encode(try readScreen())
    }

    func tap(_ field: Int) {
        lock.withLock { focused = field }
    }

    /// The first field has so many letters and does not know the shortcut, and reading takes as long as on a phone.
    func isFull(of letters: Int) {
        lock.withLock {
            fields[0].text = String(repeating: "x", count: letters)
            knowsShortcut = false
            readingTakes = 0.24
        }
    }

    /// Shows what was there when it began.
    override func readScreen() throws -> XCUIElementSnapshot {
        let (screen, time) = try lock.withLock { (try super.readScreen(), readingTakes) }
        Thread.sleep(forTimeInterval: time)
        return screen
    }

    /// A letter goes wherever the keyboard is by then.
    override func typeText(_ text: String) {
        for letter in text {
            Thread.sleep(forTimeInterval: 1 / Self.lettersPerSecond)
            lock.withLock { super.typeText(String(letter)) }
        }
    }
}

if CommandLine.arguments[1] == "serve" {
    let server = try RunnerServer(port: UInt16(CommandLine.arguments[2])!, authToken: CommandLine.arguments[3])
    server.start()
    Thread.detachNewThread {
        while let words = readLine()?.split(separator: " ") {
            let number = Int(words[1])!
            words[0] == "tap" ? GestureRouter.only.tap(number) : GestureRouter.only.isFull(of: number)
        }
        exit(0)
    }
    try server.waitForConnections()
}

let screens: [String: Element] = [
    "page": Element(.application, "Demo", id: "app", children: [
        Element(.table, id: "list", children: [
            Element(.cell, children: [Element(.staticText, "Sound"), Element(.button, "Edit")]),
            Element(.cell, id: "row.display", children: [Element(.staticText, "Display"), Element(.button, "Edit")]),
        ]),
        Element(.switch, "Wi-Fi", value: "1"),
        Element(.switch, "Bluetooth", value: "0"),
        Element(.slider, "Volume", value: 0.5, enabled: false),
        Element(.tab, "Home", selected: true),
        Element(.link, "Help", frame: .zero),
        Element(.image, frame: .null),
    ]),
    "types": Element(.application, children: (0...82).map { Element(XCUIElement.ElementType(rawValue: $0)!) }),
    "long": Element(.application, children: [Element(.textView, "Notes", value: String(repeating: "x", count: 2_000))]),
    "cut": Element(.application, children: [Element(.textField, cut, id: cut, value: cut, placeholder: cut + "?")]),
    "future": Element(.application, children: [Element(XCUIElement.ElementType(rawValue: 9_999)!)]),
    "deep": nested(Int(CommandLine.arguments[1])!),
]

let forms: [String: Element] = [
    "filled": Element(.textField, value: "Ada", placeholder: "Your name", focused: true),
    "empty": Element(.searchField, value: "Search", placeholder: "Search", focused: true),
    "without a value": Element(.textField, focused: true),
    "password": Element(.secureTextField, value: "•••", focused: true),
    "lines": Element(.textView, value: "a\nb", focused: true),
    "disabled": Element(.textField, enabled: false, focused: true),
    "on a page": Element(.webView, focused: true, children: [Element(.textField, value: "deep", focused: true)]),
    "only the page": Element(.webView, focused: true, children: [Element(.textField, value: "deep")]),
    "elsewhere": Element(.textField, value: "Ada"),
]

func find(in element: Element) -> [String: Any] {
    let screen = Element(.application, children: [Element(.button, "Send"), element])
    guard let field = try? FocusedField(in: screen) else { return [:] }
    let refusal = { (content: String) -> String in
        do { try field.check(content); return "" } catch { return (error as? FocusedField.Refusal)?.rawValue ?? "?" }
    }
    return [
        "text": field.text, "password": field.isPassword,
        "refuses one line": refusal("one"), "refuses two lines": refusal("one\ntwo"),
    ]
}

/// One app with text fields.
class PretendedPhone: AgentPhone {
    struct Field {
        var type = XCUIElement.ElementType.textField
        var label = ""
        var text = ""
        /// Shown as the value of an empty field.
        var placeholder = ""
        /// Flutter adds it to the label as long as the field is empty.
        var hint = ""
        var frame = CGRect(x: 1, y: 2, width: 30, height: 40)

        var shownLabel: String {
            let parts = text.isEmpty ? [label, hint] : [label]
            return parts.filter { !$0.isEmpty }.joined(separator: "\n")
        }
    }

    var fields: [Field]
    var focused: Int?
    var knowsShortcut = true
    var knowsDelete = true
    var handsOver = false
    /// The keyboard goes away as soon as something is deleted.
    var losesKeyboard = false
    /// The app cannot be read once something was typed or turned.
    var breaks = false
    var appTurns = true
    var appIsLandscape = false
    var isLandscape: Bool? = false
    private(set) var done = 0
    /// What happens once the phone has done this many things.
    var events: [Int: (PretendedPhone) -> Void] = [:]
    /// The numbers of the readings that fail.
    var failingReadings: Set<Int> = []
    /// The numbers of those that show the same texts as the one before.
    var lateReadings: Set<Int> = []
    /// So do all of them until the phone has done this many things.
    var tellsAfter = 0
    /// As on a web page.
    var tabMovesOn = false
    /// As on a real iPhone: Return and tab act at once, while the letters before them are still on their way.
    var lettersAreLate = false
    private var onTheWay = ""
    /// As in a code with a box for each digit: from an empty one to the one before it.
    var deleteGoesBack = false
    /// What is typed takes the place of the text.
    private var isSelected = false
    /// How many letters of the field are behind the cursor. A tap puts it where the finger was.
    var behind = 0
    /// As on many a web page with a box for each letter of a code: it takes one, and the keyboard moves on a moment
    /// later. What is typed until then is lost.
    var isCode = false
    private var movesOn = false
    /// The page before this one.
    private(set) var left: [Field] = []
    private var app = "Demo"
    private(set) var readings = 0
    private var isBroken = false
    private var shown: [Field] = []

    init(_ fields: [Field] = [], focused: Int? = nil) {
        self.fields = fields
        self.focused = focused
    }

    func readScreen() throws -> XCUIElementSnapshot {
        readings += 1
        if isBroken || failingReadings.contains(readings) { throw CocoaError(.featureUnsupported) }
        if readings == 1 || (done >= tellsAfter && !lateReadings.contains(readings)) { shown = fields }
        let elements = shown.enumerated().map { index, field in
            Element(
                field.type, field.shownLabel, value: field.text.isEmpty ? field.placeholder : field.text,
                frame: field.frame, placeholder: field.placeholder, focused: index == focused)
        }
        arrive()
        let size = appIsLandscape ? CGSize(width: 800, height: 400) : CGSize(width: 400, height: 800)
        return Element(.application, app, frame: CGRect(origin: .zero, size: size), children: elements)
    }

    /// Another page, whose only field has the keyboard.
    func opens(_ field: Field, in app: String = "Demo") {
        (left, fields, focused, self.app) = (fields, [field], 0, app)
    }

    private func arrive() {
        if let focused, !onTheWay.isEmpty { fields[focused].text += onTheWay }
        onTheWay = ""
        if movesOn, let place = focused, place + 1 < fields.count { focused = place + 1 }
        movesOn = false
    }

    private func isDone() {
        done += 1
        events[done]?(self)
    }

    func typeText(_ text: String) {
        defer { isDone() }
        guard var place = focused else { return }
        if isCode {
            if isSelected || fields[place].text.isEmpty { fields[place].text = String(text.prefix(1)) }
            (isSelected, movesOn) = (false, true)
            return
        }
        if isSelected { fields[place].text = "" }
        isSelected = false
        for character in text {
            if tabMovesOn, character == "\t" {
                place += 1
                focused = place
            } else if String(character) != XCUIKeyboardKey.delete.rawValue {
                let isKey = character.isNewline || character == "\t"
                if lettersAreLate, !isKey { onTheWay.append(character) } else { insert(character, into: place) }
            } else if knowsDelete, fields[place].text.count > behind {
                let end = fields[place].text.index(fields[place].text.endIndex, offsetBy: -behind)
                fields[place].text.remove(at: fields[place].text.index(before: end))
                if losesKeyboard { focused = nil }
            }
        }
        if handsOver { focused = place + 1 }
        isBroken = breaks
    }

    private func insert(_ character: Character, into place: Int) {
        let end = fields[place].text.endIndex
        fields[place].text.insert(character, at: fields[place].text.index(end, offsetBy: -behind))
    }

    func moveToEnd() {
        behind = 0
    }

    func selectAll() {
        isSelected = knowsShortcut
    }

    func selectAllAndDelete() {
        defer { isDone() }
        guard knowsShortcut, var place = focused else { return }
        if deleteGoesBack, place > 0, fields[place].text.isEmpty { place -= 1 }
        (fields[place].text, behind) = ("", 0)
        focused = losesKeyboard ? nil : place
    }

    func turn(landscape: Bool) {
        isLandscape = landscape
        if appTurns { appIsLandscape = landscape }
        isBroken = breaks
    }
}

/// Fields in one line, each as wide as one letter needs.
func boxes(_ texts: [String], type: XCUIElement.ElementType = .textField, isCode: Bool = true) -> PretendedPhone {
    let fields = texts.enumerated().map { index, text in
        PretendedPhone.Field(type: type, text: text, frame: CGRect(x: 10 + index * 44, y: 200, width: 36, height: 40))
    }
    let phone = PretendedPhone(fields, focused: 0)
    phone.isCode = isCode
    return phone
}

/// `place`: among those of that name. `index`: among all.
func named(_ label: String, password: Bool = false, place: Int = 0, index: Int = 0) -> [String: Any] {
    [
        "identifier": "", "label": label, "placeholder": "", "password": password, "place": place, "index": index,
    ]
}

/// What the Runner answers, and what is in the fields then.
func told(_ phone: PretendedPhone, _ work: (PretendedPhone) throws -> [String: Any]) -> [String: Any] {
    var told: [String: Any]
    let begun = Date()
    do { told = ["answer": try work(phone)] } catch { told = ["error": error.localizedDescription] }
    told["took"] = Date().timeIntervalSince(begun)
    told["fields"] = phone.fields.map(\.text)
    told["left"] = phone.left.map(\.text)
    told["landscape"] = phone.isLandscape
    told["done"] = phone.done
    told["readings"] = phone.readings
    return told
}

func enter(_ content: String, clear: Bool = true, into field: Any = NSNull(), _ phone: PretendedPhone) -> [String: Any] {
    told(phone) { try AgentRoutes.enterText(["content": content, "clear": clear, "field": field], on: $0) }
}

/// Somebody waits only until the phone has been given this many things to do.
func enter(_ content: String, hangsUpAfter count: Int, _ phone: PretendedPhone) -> [String: Any] {
    told(phone) { phone in
        try AgentRoutes.enterText(["content": content, "clear": true], on: phone, while: { phone.done < count })
    }
}

func submit(_ field: Any, isWanted: Bool = true, _ phone: PretendedPhone) -> [String: Any] {
    told(phone) { try AgentRoutes.submit(["field": field], on: $0, while: { isWanted }) }
}

func turn(landscape: Bool, _ change: (PretendedPhone) -> Void) -> [String: Any] {
    let phone = PretendedPhone()
    change(phone)
    return told(phone) { try AgentRoutes.setOrientation(["landscape": landscape], on: $0, limit: 0.3) }
}

/// A login next to a chat, with the keyboard in one of them.
func login(focused: Int?) -> PretendedPhone {
    PretendedPhone([.init(type: .secureTextField, label: "Password"), .init(label: "Chat", text: "draft")], focused: focused)
}

func changed(_ phone: PretendedPhone, _ change: (PretendedPhone) -> Void) -> PretendedPhone {
    change(phone)
    return phone
}

/// Types sixty letters into the only field of a page, in three pieces.
func enterLong(_ field: PretendedPhone.Field, _ change: (PretendedPhone) -> Void) -> [String: Any] {
    enter(String(repeating: "x", count: 60), changed(PretendedPhone([field], focused: 0), change))
}

let comment = PretendedPhone.Field(label: "Comment")
let search = PretendedPhone.Field(label: "Another page: Search")
let sixty = String(repeating: "o", count: 60)
let twins = { PretendedPhone([.init(text: "one"), .init(text: "two")], focused: 1) }
let password = named("Password", password: true)
/// A field of a web page, and the next one.
let page = { PretendedPhone([.init(type: .textView, label: "Notes"), .init(label: "Mail")], focused: 0) }
/// A field that shows its hint in its label only while it is empty, below another one without a name.
func hinted(_ text: String, above: String = "", focused: Int = 1) -> PretendedPhone {
    PretendedPhone([.init(text: above), .init(text: text, hint: "Message")], focused: focused)
}
func alone(_ field: PretendedPhone.Field, _ change: (PretendedPhone) -> Void = { _ in }) -> PretendedPhone {
    changed(PretendedPhone([field], focused: 0), change)
}
let message = named("Message", index: 1)
let typing: [String: [String: Any]] = [
    "the field that is meant": enter("hi", into: named("Chat"), login(focused: 1)),
    "whichever has the keyboard": enter("!", clear: false, login(focused: 1)),
    "the keyboard moved on": enter("hunter2", into: password, login(focused: 1)),
    "no keyboard": enter("hunter2", into: password, login(focused: nil)),
    "the field is gone": enter("hi", into: named("Name"), login(focused: 1)),
    "a password field of that name": enter("hi", into: named("Chat", password: true), login(focused: 1)),
    "a password": enter("hunter2", into: password, login(focused: 0)),
    "the first of two": enter("x", into: named(""), twins()),
    "the second of two": enter("x", into: named("", place: 1), twins()),
    "the third of two": enter("x", into: named("", place: 2), twins()),
    "half a name": enter("x", into: ["label": "Chat"], login(focused: 1)),
    "no shortcut": enter("x", changed(twins()) { $0.knowsShortcut = false }),
    "cannot be emptied": enter("x", changed(twins()) { ($0.knowsShortcut, $0.knowsDelete) = (false, false) }),
    "the keyboard goes away with the old text": enter("x", changed(twins()) { $0.losesKeyboard = true }),
    "and without the shortcut": enter("x", changed(twins()) { ($0.losesKeyboard, $0.knowsShortcut) = (true, false) }),
    "not readable once it is emptied": enter("x", changed(twins()) { ($0.breaks, $0.knowsShortcut) = (true, false) }),
    "nobody waits at the start": enter("x", hangsUpAfter: 0, twins()),
    "nobody waits once it is emptied": enter("x", hangsUpAfter: 1, twins()),
    "nobody waits after the first letters": enter(String(repeating: "x", count: 50), hangsUpAfter: 2, twins()),
    "nobody waits while a long text is deleted": enter(
        "x", hangsUpAfter: 2,
        changed(PretendedPhone([.init(text: "one"), .init(text: String(repeating: "x", count: 50))], focused: 1)) {
            $0.knowsShortcut = false
        }),
    "another page": enterLong(comment) { $0.events[1] = { $0.opens(search) } },
    "another page after a field without a name": enterLong(.init()) { $0.events[1] = { $0.opens(search) } },
    "another page that looks the same": enterLong(.init()) { $0.events[2] = { $0.opens(.init()) } },
    "another page that looks the same but for its text": enterLong(.init()) {
        $0.events[2] = { $0.opens(.init(text: "draft")) }
    },
    "the same field in another app": enterLong(comment) { $0.events[1] = { $0.opens(comment, in: "Other") } },
    "another page once it is emptied": enterLong(.init(label: "Comment", text: "old")) {
        $0.events[1] = { $0.opens(search) }
    },
    "another page while a long text is deleted": enterLong(.init(label: "Comment", text: sixty)) {
        $0.knowsShortcut = false
        $0.events[2] = { $0.opens(.init(label: "Another page: Search", text: "draft")) }
    },
    "a hint in the label": enterLong(.init(label: "Comment", text: "old", hint: "Be kind")) { _ in },
    "a hint for a label": enterLong(.init(text: "old", hint: "Be kind")) { _ in },
    "a hint and no shortcut": enterLong(.init(text: sixty, hint: "Be kind")) { $0.knowsShortcut = false },
    "a hint for a long password": enterLong(.init(type: .secureTextField, text: "old", hint: "Be kind")) { _ in },
    "a hint and a corrected letter": enterLong(.init(hint: "Be kind")) {
        $0.events[1] = { $0.fields[0].text.removeLast() }
    },
    "one reading fails": enterLong(comment) { $0.failingReadings = [2] },
    "two readings in a row fail": enterLong(comment) { $0.failingReadings = [2, 3] },
    "the first reading fails": enter("x", alone(comment) { $0.failingReadings = [1] }),
    "the first two readings fail": enter("x", alone(comment) { $0.failingReadings = [1, 2] }),
    "return when the first two readings fail": submit(NSNull(), alone(comment) { $0.failingReadings = [1, 2] }),
    "a content like the placeholder": enter("5", alone(.init(label: "Quantity", text: "0", placeholder: "0"))),
    "a content like the placeholder goes away": enter(
        "", alone(.init(label: "Quantity", text: "0", placeholder: "0"))),
    "an empty box of a code": enter(
        "7", changed(PretendedPhone([.init(text: "1", placeholder: "0"), .init(placeholder: "0")], focused: 1)) {
            $0.deleteGoesBack = true
        }),
    "a text goes away": enter("", alone(.init(label: "Name", text: "Ada"))),
    "a text makes way for the placeholder": enter("", alone(.init(label: "Name", text: "Ada", placeholder: "Your name"))),
    "a text like the placeholder": enter("0", clear: false, alone(.init(label: "Quantity", placeholder: "0"))),
    "a text that becomes the placeholder": enter(
        "0", clear: false, alone(.init(label: "Price", text: "1", placeholder: "10"))),
    "a text that the app does not take": enter(
        "123456789", clear: false,
        alone(.init(label: "Name", placeholder: "Your name")) { $0.events[1] = { $0.fields[0].text = "" } }),
    "behind a text": enter(
        " again", clear: false, alone(.init(type: .textView, label: "Notes", text: "one two three")) { $0.behind = 6 }),
    "behind a text of many letters": enter(
        "the end", clear: false,
        alone(.init(type: .textView, label: "Notes", text: String(repeating: "x", count: 2_000)))),
    "a text goes away from both sides of the cursor": enter(
        "new", alone(.init(label: "Name", text: "one two three")) { ($0.knowsShortcut, $0.behind) = (false, 6) }),
    "a field that is empty": enter("x", alone(comment)),
    "a long text goes away late": enter(
        "new", alone(.init(label: "Comment", text: String(repeating: "o", count: 45))) { $0.tellsAfter = 2 }),
    "a text goes away later": enter(
        "new", alone(.init(label: "Comment", text: "ten letter")) { $0.lateReadings = [2, 3, 4] }),
    "a hint comes late": enter(
        String(repeating: "x", count: 60),
        alone(.init(text: String(repeating: "o", count: 45), hint: "Be kind")) { $0.tellsAfter = 2 }),
    "a text comes late": enter("hello world", clear: false, alone(comment) { $0.lateReadings = [2, 3] }),
    "a hint goes away late": enterLong(.init(hint: "Be kind")) { $0.lateReadings = [2] },
    "a text that the app rewrites": enter("hello", clear: false, alone(comment) {
        $0.events[1] = { $0.fields[0].text = "HELLO" }
    }),
    "a tab in one line": enter("Ada\tada@example.org", clear: false, changed(page()) { $0.fields[0].type = .textField }),
    "a tab that moves on": enter("Ada\tada@example.org", clear: false, changed(page()) { $0.tabMovesOn = true }),
    "a tab that stays": enter("a\tb", clear: false, page()),
    "lines and late letters": enter("One\nTwo\n\nThree\n", clear: false, changed(page()) { $0.lettersAreLate = true }),
    "a tab and late letters": enter("a\tb", clear: false, changed(page()) { $0.lettersAreLate = true }),
    "lines that the app rewrites": enter("One\nTwo", clear: false, changed(page()) {
        $0.events[1] = { $0.fields[0].text = "Ones!" }
    }),
    "a password and late letters": enter("hunter2", into: password, changed(login(focused: 0)) {
        ($0.lettersAreLate, $0.events[1]) = (true, { $0.lateReadings = [3] })
    }),
    "a text that is cut": enter("x", clear: false, into: named("A\u{FFFD}"), alone(.init(label: cut, text: cut))),
    "return after the hint went away": submit(message, hinted("hi")),
    "return after the hint came back": submit(named("", place: 1, index: 1), hinted("")),
    "return in another field that has a name": submit(named(""), alone(.init(label: "Your name"))),
    "return on another page": submit(message, PretendedPhone([.init(), .init()], focused: 1)),
    "return above": submit(message, hinted("hi", above: "one", focused: 0)),
    "a code": enter("246810", clear: false, boxes(["", "", "", "", "", ""])),
    "a code over an old one": enter("2468", boxes(["1", "3", "", "7"])),
    "a code of dots": enter("2468", boxes(["", "", "", ""], type: .secureTextField)),
    "a code behind which another page comes": enter("24", changed(boxes(["", ""])) { $0.events[2] = { $0.opens(comment) } }),
    "a code while another page comes": enter("2468", changed(boxes(["", "", "", ""])) {
        $0.events[2] = { $0.opens(comment) }
    }),
    "a code that nobody waits for": enter("2468", hangsUpAfter: 2, boxes(["", "", "", ""])),
    "a month and a year": enter("12", boxes(["", ""], isCode: false)),
    "an old month and a year": enter("12", boxes(["05", "27"], isCode: false)),
    "a code in boxes": enter("1", changed(PretendedPhone([.init(), .init()], focused: 0)) { $0.handsOver = true }),
    "not readable afterwards": enter("x", changed(twins()) { $0.breaks = true }),
    "return": submit(named("Chat"), login(focused: 1)),
    "return for whichever": submit(NSNull(), login(focused: 1)),
    "return after the keyboard moved on": submit(password, login(focused: 1)),
    "return for nobody": submit(named("Chat"), isWanted: false, login(focused: 1)),
]
let turning: [String: [String: Any]] = [
    "to the side": turn(landscape: true) { _ in },
    "back": turn(landscape: false) { ($0.isLandscape, $0.appIsLandscape) = (true, true) },
    "an app that stays upright": turn(landscape: true) { $0.appTurns = false },
    "upright in a phone that is turned": turn(landscape: false) { $0.isLandscape = true },
    "a phone that lies flat": turn(landscape: false) { $0.isLandscape = nil },
    "one reading fails before it turns": turn(landscape: true) { $0.failingReadings = [1] },
    "not readable while it turns": turn(landscape: true) { ($0.breaks, $0.appTurns) = (true, false) },
]

let printed: [String: Any] = [
    "screens": screens.mapValues(ControlTree.encode).merging(forms.mapValues(ControlTree.encode)) { one, _ in one },
    "fields": forms.mapValues(find), "typing": typing, "turning": turning,
]
FileHandle.standardOutput.write(try JSONSerialization.data(withJSONObject: printed))
