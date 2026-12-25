import XCTest

/// Tells a text field from the others while its text changes and the keyboard moves it.
struct FieldName: Equatable {
    let identifier: String
    let label: String
    let placeholder: String
    let isPassword: Bool

    init(of element: XCUIElementSnapshot) {
        identifier = element.identifier.withoutHalves
        label = element.label.withoutHalves
        placeholder = element.placeholderValue?.withoutHalves ?? ""
        isPassword = element.elementType == .secureTextField
    }

    init?(_ sent: [String: Any]) {
        guard let identifier = sent["identifier"] as? String, let label = sent["label"] as? String,
              let placeholder = sent["placeholder"] as? String,
              let isPassword = (sent["password"] as? NSNumber)?.boolValue else { return nil }
        (self.identifier, self.label, self.placeholder, self.isPassword) = (identifier, label, placeholder, isPassword)
    }

    /// Some apps add the hint of a field to its label as long as it is empty.
    func isSame(butForHintOf other: FieldName) -> Bool {
        (identifier, placeholder, isPassword) == (other.identifier, other.placeholder, other.isPassword)
            && (label.hasPrefix(other.label) || other.label.hasPrefix(label))
    }

    /// Whether this is what `before` became when a text took the place of the hint.
    func hasLostHint(of before: FieldName) -> Bool {
        isSame(butForHintOf: before) && label.count < before.label.count
    }
}

/// The field the host means. It takes this from an earlier control tree.
struct WantedField {
    let name: FieldName
    /// How many fields of the same name come before it.
    let place: Int
    /// How many fields of any name do.
    let index: Int

    init?(_ sent: [String: Any]) {
        guard let name = FieldName(sent), let place = (sent["place"] as? NSNumber)?.intValue,
              let index = (sent["index"] as? NSNumber)?.intValue else { return nil }
        (self.name, self.place, self.index) = (name, place, index)
    }
}

/// The text field that has the keyboard, as one snapshot shows it.
struct FocusedField {
    /// Why nothing may be typed. The host knows these words.
    enum Refusal: String, Error {
        case focus, gone, disabled, line, full, unreadable
    }

    /// Autocorrection changes the length of a text by no more than this while a piece of it is typed.
    private static let corrected = 5

    /// Dots, for a password. An empty field shows its placeholder as its value, so a text like that counts as none.
    var text: String { value == name.placeholder ? "" : value }
    let value: String
    var isPassword: Bool { name.isPassword }
    private let name: FieldName
    /// The name of the app.
    private let app: String
    private let isEnabled: Bool
    private let takesLines: Bool
    /// Among all text fields of the screen.
    private let index: Int
    /// How many boxes for one letter of a code are in a row from this one on. Zero: this is none.
    let boxes: Int

    /// Without `wanted`, whichever has the keyboard. `hasTyped`: the host may have seen it before it typed there.
    init(in screen: XCUIElementSnapshot, wanted: WantedField? = nil, hasTyped: Bool = false) throws {
        let fields = Self.fields(in: screen)
        if let wanted, !(hasTyped && Self.hasLostHint(wanted, in: fields)) {
            let same = fields.filter { FieldName(of: $0) == wanted.name }
            guard same.indices.contains(wanted.place) else { throw Refusal.gone }
            guard same[wanted.place].hasKeyboard else { throw Refusal.focus }
        }
        // The innermost one, which comes last: a combo box has the focus as well as the field in it.
        guard let index = fields.lastIndex(where: { $0.hasKeyboard }) else { throw Refusal.focus }
        let element = fields[index]
        self.index = index
        boxes = Self.boxes(in: fields[index...])
        value = Self.value(of: element)
        name = FieldName(of: element)
        app = screen.label
        isEnabled = element.isEnabled
        takesLines = element.elementType == .textView
    }

    /// A line break in a field of one line would press Return there, and a tab moves on to the next field.
    func check(_ content: String) throws {
        guard isEnabled else { throw Refusal.disabled }
        if !takesLines, content.contains(where: { $0.isNewline || $0 == "\t" }) { throw Refusal.line }
    }

    /// Whether `content` has been added to `before`, wherever the cursor was.
    func holds(_ content: String, addedTo before: String) -> Bool {
        value.count == before.count + content.count && value.contains(content)
    }

    /// Whether the keyboard stayed in `before`, whose text should be longer by this many letters now. The length only
    /// counts when the label is another one.
    func isSame(as before: FocusedField, longerBy letters: Int) -> Bool {
        guard app == before.app, index == before.index else { return false }
        if name == before.name { return true }
        let isAsLong = abs(text.count - before.text.count - letters) <= Self.corrected
        return isAsLong && name.isSame(butForHintOf: before.name)
    }

    /// Whether this is the box behind that one.
    func isNext(after box: FocusedField) -> Bool {
        app == box.app && index == box.index + 1
    }

    /// What so many boxes from this one on say together.
    func code(of letters: Int, in screen: XCUIElementSnapshot) -> String? {
        let fields = Self.fields(in: screen)
        guard screen.label == app, fields.indices.contains(index + letters - 1) else { return nil }
        return fields[index..<index + letters].map { field in
            let value = Self.value(of: field)
            return value == FieldName(of: field).placeholder ? "" : value
        }.joined()
    }

    /// They are of one size, no wider than a letter needs, and side by side.
    private static func boxes(in fields: ArraySlice<XCUIElementSnapshot>) -> Int {
        guard let first = fields.first, first.frame.width < 2 * first.frame.height else { return 0 }
        let pairs = zip(fields, fields.dropFirst()).prefix { box, next in
            let (one, other) = (box.frame, next.frame)
            let isAlike = abs(one.width - other.width) < 2 && abs(one.minY - other.minY) < 2
            let gap = other.minX - one.maxX
            return box.elementType == next.elementType && isAlike && -2 < gap && gap < one.width
        }
        return pairs.count + 1
    }

    /// Whether it is where it was, has the keyboard and a text, and nothing but its hint is gone.
    private static func hasLostHint(_ wanted: WantedField, in fields: [XCUIElementSnapshot]) -> Bool {
        guard fields.indices.contains(wanted.index) else { return false }
        let field = fields[wanted.index]
        let name = FieldName(of: field)
        let isEmpty = [name.placeholder, ""].contains(value(of: field))
        return field.hasKeyboard && !isEmpty && name.hasLostHint(of: wanted.name)
    }

    private static func value(of element: XCUIElementSnapshot) -> String {
        (element.wholeValue as? String)?.withoutHalves ?? ""
    }

    /// In the order of the control tree.
    private static func fields(in element: XCUIElementSnapshot) -> [XCUIElementSnapshot] {
        let inside = element.children.flatMap(fields)
        return editable.contains(element.elementType) ? [element] + inside : inside
    }

    private static let editable: Set<XCUIElement.ElementType> = [
        .textField, .secureTextField, .searchField, .textView, .comboBox,
    ]
}

extension String {
    /// An app may cut a text in the middle of an emoji. JSON cannot carry half of one.
    var withoutHalves: String { String(decoding: utf8, as: UTF8.self) }
}

extension XCUIElementSnapshot {
    /// Not public in XCTest, which uses it itself before it types.
    var hasKeyboard: Bool {
        guard let object = self as? NSObject, object.responds(to: Selector(("hasKeyboardFocus"))) else { return false }
        return object.value(forKey: "hasKeyboardFocus") as? Bool ?? false
    }

    /// A snapshot has only the first 512 characters of a text. XCTest gets the rest when it is asked for the value,
    /// but not without a source, and it takes that away from the snapshots that it hands out.
    var wholeValue: Any? {
        let isCut = Selector(("isTruncatedValue")), setSource = Selector(("setDataSource:"))
        let source = Selector(("accessibilityInterface"))
        guard let object = self as? NSObject, object.responds(to: isCut), object.responds(to: setSource),
              object.value(forKey: "isTruncatedValue") as? Bool == true, XCUIDevice.shared.responds(to: source)
        else { return value }
        object.perform(setSource, with: XCUIDevice.shared.perform(source)?.takeUnretainedValue())
        return value
    }
}
