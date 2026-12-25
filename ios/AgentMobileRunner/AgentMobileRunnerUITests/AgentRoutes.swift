import XCTest

/// What the routes for an outside agent need of the phone. The test on a Mac puts a pretended one in its place.
protocol AgentPhone: AnyObject {
    /// One snapshot of the app in front.
    func readScreen() throws -> XCUIElementSnapshot
    func typeText(_ text: String)
    /// What is typed next goes behind the text.
    func moveToEnd()
    /// What is typed next takes the place of the text.
    func selectAll()
    func selectAllAndDelete()
    /// Of the phone, whatever the app makes of it. `nil`: it lies flat.
    var isLandscape: Bool? { get }
    func turn(landscape: Bool)
}

#if os(iOS)
extension GestureRouter {
    func moveToEnd() {
        ForegroundApplicationResolver.foregroundApplication()?.withoutWaiting {
            $0.typeKey(.downArrow, modifierFlags: .command)
        }
    }

    func selectAll() {
        ForegroundApplicationResolver.foregroundApplication()?.withoutWaiting {
            $0.typeKey("a", modifierFlags: .command)
        }
    }
}
#endif

private extension AgentPhone {
    /// XCTest fails to read a screen now and then.
    func screen() throws -> XCUIElementSnapshot {
        if let screen = try? readScreen() { return screen }
        return try readScreen()
    }
}

/// The routes for an outside agent. They look before they act and tell what became of it, unlike `typeText` and the
/// others, which the command line tool uses. `isWanted`: somebody still waits for the answer. Whoever hung up may have
/// done so because a person uses the phone now.
enum AgentRoutes {
    /// Types only into an editable field that has the keyboard, and tells what is there before and after.
    static func enterText(
        _ params: [String: Any], on phone: AgentPhone, while isWanted: @escaping () -> Bool = { true }
    ) throws -> [String: Any] {
        guard let content = params["content"] as? String else {
            throw RunnerRouteError.invalidArguments("enterText requires content")
        }
        return try orRefused {
            let field = try focusedField(params, on: phone)
            try field.check(content)
            var typing = Typing(phone: phone, isWanted: isWanted, field: field)
            let clears = (params["clear"] as? NSNumber)?.boolValue == true
            var answer: [String: Any] = ["password": field.isPassword]
            var rest = content[...]
            if content.count > 1, field.boxes >= content.count, clears || field.text.isEmpty {
                rest = try typing.fill(content)
                if rest.isEmpty {
                    answer["boxes"] = true
                    if !field.isPassword, let code = typing.code(content, from: field) {
                        (answer["before"], answer["after"]) = ("", code)
                    }
                    return answer
                }
            } else if clears {
                try typing.clear(for: content)
            } else if !field.text.isEmpty {
                phone.moveToEnd()
            }
            let before = rest.count < content.count ? "" : typing.field.text
            try typing.type(String(rest))
            let isTyped = { (field: FocusedField) in field.holds(content, addedTo: before) }
            // Return may come next, and would overtake the last letters. Of a password only the length tells.
            let isThere = { (typing: Typing) in
                field.isPassword ? typing.isTold : content.isEmpty || isTyped(typing.field)
            }
            // An error now would say that nothing was typed. A field may also hand the keyboard to the next one.
            if (try? typing.look(until: isThere)) != nil, !field.isPassword {
                answer["before"] = before
                answer["after"] = isTyped(typing.field) ? typing.field.value : typing.field.text
            }
            return answer
        }
    }

    static func submit(
        _ params: [String: Any], on phone: AgentPhone, while isWanted: @escaping () -> Bool = { true }
    ) throws -> [String: Any] {
        try orRefused {
            let field = try focusedField(params, on: phone, hasTyped: true)
            var typing = Typing(phone: phone, isWanted: isWanted, field: field)
            try typing.type("\n")
            return ["ok": true]
        }
    }

    /// Answers what the app really does: many stay upright.
    static func setOrientation(
        _ params: [String: Any], on phone: AgentPhone, limit: TimeInterval = 2
    ) throws -> [String: Any] {
        guard let landscape = (params["landscape"] as? NSNumber)?.boolValue else {
            throw RunnerRouteError.invalidArguments("missing landscape")
        }
        var shown = try showsLandscape(phone)
        // An app that stays as it is hides that the phone is turned, and the next app would show it.
        if shown != landscape || phone.isLandscape != landscape { phone.turn(landscape: landscape) }
        let deadline = Date(timeIntervalSinceNow: limit)
        while shown != landscape && Date() < deadline {
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.1))
            // It may not be readable while it turns.
            shown = (try? showsLandscape(phone)) ?? shown
        }
        if shown != landscape { phone.turn(landscape: shown) }
        return ["landscape": shown]
    }

    private static func showsLandscape(_ phone: AgentPhone) throws -> Bool {
        let frame = try phone.screen().frame
        return frame.width > frame.height
    }

    private static func focusedField(
        _ params: [String: Any], on phone: AgentPhone, hasTyped: Bool = false
    ) throws -> FocusedField {
        let sent = params["field"].flatMap { $0 is NSNull ? nil : $0 }
        let wanted = (sent as? [String: Any]).flatMap(WantedField.init)
        if sent != nil, wanted == nil { throw RunnerRouteError.invalidArguments("field is not complete") }
        // Any other error would leave open whether something was typed.
        guard let screen = try? phone.screen() else { throw FocusedField.Refusal.unreadable }
        return try FocusedField(in: screen, wanted: wanted, hasTyped: hasTyped)
    }

    private static func orRefused(_ work: () throws -> [String: Any]) throws -> [String: Any] {
        do { return try work() } catch let why as FocusedField.Refusal { return ["refused": why.rawValue] }
    }
}

/// Types into the field that has the keyboard, piece by piece, and stops when the keyboard is somewhere else.
private struct Typing {
    /// Not a `Refusal`, which says that nothing was typed. The host takes any other error for an unknown outcome.
    enum Interruption: String, LocalizedError {
        case nobodyWaits = "nobody waits for it any more"
        case focus = "the keyboard left the field while the text was typed"
        case lost = "the text went away from the field while it was typed"
        case unreadable = "the screen could not be read while the text was typed"

        var errorDescription: String? { rawValue }
    }

    /// They take a real phone about a second, and nothing stops it once it has begun.
    private static let lettersAtOnce = 20
    /// A busy app needs a moment to tell what is in a field. Android waits as long.
    private static let patience: TimeInterval = 0.8

    let phone: AgentPhone
    let isWanted: () -> Bool
    /// As it was at the last look.
    private(set) var field: FocusedField
    /// How much longer its text should be than it was then.
    private var growth = 0
    /// Whether the app has told everything that was typed.
    var isTold: Bool { growth == 0 }

    init(phone: AgentPhone, isWanted: @escaping () -> Bool, field: FocusedField) {
        (self.phone, self.isWanted, self.field) = (phone, isWanted, field)
    }

    /// Not every field has a name. One without it that holds nothing of what was there or was typed is another one, or
    /// the app has taken the text, for example to send it. The rest would be a text of its own.
    ///
    /// `deletes`: the text is made of delete keys.
    mutating func type(_ text: String, deletes: Bool = false) throws {
        var rest = text[...]
        while !rest.isEmpty {
            guard isWanted() else { throw Interruption.nobodyWaits }
            let piece = Self.nextPiece(of: rest)
            phone.typeText(String(piece))
            expect(deletes ? -piece.count : piece.count)
            rest = rest.dropFirst(piece.count)
            if rest.isEmpty { return }
            let before = field.text
            // These two overtake letters that are still on their way.
            if rest.first.map(Self.isKey) == true { try look(until: \.isTold) } else { try look() }
            if deletes, field.text.isEmpty { return }
            guard field.text.hasPrefix(before.prefix(1)) || field.value.contains(piece) else {
                throw Interruption.lost
            }
        }
    }

    /// One letter into each box of a code. The app moves the keyboard on, and what is typed until then is lost. Gives
    /// what is left if the keyboard stays in one of them, which then takes more letters than one.
    mutating func fill(_ content: String) throws -> Substring {
        var rest = content[...]
        while let letter = rest.first {
            guard isWanted() else { throw Interruption.nobodyWaits }
            if !field.text.isEmpty { phone.selectAll() }
            phone.typeText(String(letter))
            rest = rest.dropFirst()
            if try !rest.isEmpty && !hasMovedOn() { return rest }
        }
        return rest
    }

    private mutating func hasMovedOn() throws -> Bool {
        let deadline = Date(timeIntervalSinceNow: Self.patience)
        while isWanted() {
            guard let screen = try? phone.screen() else { throw Interruption.unreadable }
            let now = try? FocusedField(in: screen)
            if let now, now.isNext(after: field) {
                field = now
                return true
            }
            if Date() >= deadline {
                guard let now, now.isSame(as: field, longerBy: 1) else { throw Interruption.focus }
                field = now
                return false
            }
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.1))
        }
        throw Interruption.nobodyWaits
    }

    /// What the boxes say, `content` if that comes in time. `nil`: they are gone, because the code was complete.
    func code(_ content: String, from first: FocusedField) -> String? {
        let deadline = Date(timeIntervalSinceNow: Self.patience)
        while true {
            let code = (try? phone.screen()).flatMap { first.code(of: content.count, in: $0) }
            if code == content || code == nil || Date() >= deadline { return code }
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.1))
        }
    }

    /// Such a key only comes first, or it would overtake the letters before it. A tab goes to the next field on a web
    /// page, so nothing follows it at once.
    private static func nextPiece(of rest: Substring) -> Substring {
        if rest.first == "\t" { return rest.prefix(1) }
        let letters = rest.prefix(lettersAtOnce).dropFirst().prefix { !isKey($0) }
        return rest[..<letters.endIndex]
    }

    private static func isKey(_ character: Character) -> Bool {
        character.isNewline || character == "\t"
    }

    /// Nothing gets shorter than empty.
    private mutating func expect(_ letters: Int) {
        growth = max(-field.text.count, growth + letters)
    }

    /// Looks at the field again, which must still have the keyboard.
    private mutating func look() throws {
        guard let screen = try? phone.screen() else { throw Interruption.unreadable }
        guard let now = try? FocusedField(in: screen), now.isSame(as: field, longerBy: growth) else {
            throw Interruption.focus
        }
        let grown = now.text.count - field.text.count
        field = now
        // What the app has not told yet may still come.
        expect(-grown)
    }

    /// Gives up after a moment, which is no error: an app may write a text in its own way.
    mutating func look(until isDone: (Self) -> Bool) throws {
        let deadline = Date(timeIntervalSinceNow: Self.patience)
        try look()
        while !isDone(self), isWanted(), Date() < deadline {
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 0.1))
            try look()
        }
    }

    /// So that nothing but `content` is in the field once that is typed.
    mutating func clear(for content: String) throws {
        if field.value.isEmpty { return }
        guard isWanted() else { throw Interruption.nobodyWaits }
        // What looks like the placeholder may be a text. Delete in an empty box for one digit of a code goes back to
        // the box before it.
        if field.text.isEmpty, !content.isEmpty { return phone.selectAll() }
        // Whatever goes wrong once this has begun, some of the text may be gone.
        do { try empty() } catch { throw FocusedField.Refusal.full }
    }

    /// Selecting everything does not depend on where the cursor is. Not every field knows the shortcut, so the rest is
    /// deleted from the cursor on.
    private mutating func empty() throws {
        phone.selectAllAndDelete()
        expect(-field.text.count)
        try look { $0.field.text.isEmpty }
        if field.text.isEmpty { return }
        phone.moveToEnd()
        try type(String(repeating: XCUIKeyboardKey.delete.rawValue, count: field.text.count), deletes: true)
        try look { $0.field.text.isEmpty }
        guard field.text.isEmpty else { throw FocusedField.Refusal.full }
    }
}
