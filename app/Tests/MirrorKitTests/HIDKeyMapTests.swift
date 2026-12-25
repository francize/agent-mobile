import AppKit
import Carbon.HIToolbox
import Testing
@testable import MirrorKit

@Suite struct HIDKeyMapTests {
    private func usage(_ code: Int) -> UInt16? { HIDKeyMap.usage(keyCode: UInt16(code)) }

    @Test func lettersFollowTheAlphabet() {
        let codes = [
            kVK_ANSI_A, kVK_ANSI_B, kVK_ANSI_C, kVK_ANSI_D, kVK_ANSI_E, kVK_ANSI_F, kVK_ANSI_G,
            kVK_ANSI_H, kVK_ANSI_I, kVK_ANSI_J, kVK_ANSI_K, kVK_ANSI_L, kVK_ANSI_M, kVK_ANSI_N,
            kVK_ANSI_O, kVK_ANSI_P, kVK_ANSI_Q, kVK_ANSI_R, kVK_ANSI_S, kVK_ANSI_T, kVK_ANSI_U,
            kVK_ANSI_V, kVK_ANSI_W, kVK_ANSI_X, kVK_ANSI_Y, kVK_ANSI_Z,
        ]
        #expect(codes.map(usage) == (0x04...0x1D).map { $0 })
    }

    @Test func digitsStartAtOneAndEndWithZero() {
        let codes = [
            kVK_ANSI_1, kVK_ANSI_2, kVK_ANSI_3, kVK_ANSI_4, kVK_ANSI_5,
            kVK_ANSI_6, kVK_ANSI_7, kVK_ANSI_8, kVK_ANSI_9, kVK_ANSI_0,
        ]
        #expect(codes.map(usage) == (0x1E...0x27).map { $0 })
    }

    /// Usage names from the USB HID Usage Tables, keyboard page.
    static let named: [(Int, UInt16)] = [
        (kVK_Return, 0x28), (kVK_Escape, 0x29), (kVK_Delete, 0x2A), (kVK_Tab, 0x2B), (kVK_Space, 0x2C),
        (kVK_ANSI_Minus, 0x2D), (kVK_ANSI_Equal, 0x2E), (kVK_ANSI_LeftBracket, 0x2F),
        (kVK_ANSI_RightBracket, 0x30), (kVK_ANSI_Backslash, 0x31), (kVK_ANSI_Semicolon, 0x33),
        (kVK_ANSI_Quote, 0x34), (kVK_ANSI_Grave, 0x35), (kVK_ANSI_Comma, 0x36),
        (kVK_ANSI_Period, 0x37), (kVK_ANSI_Slash, 0x38), (kVK_ISO_Section, 0x64),
        (kVK_Home, 0x4A), (kVK_PageUp, 0x4B), (kVK_ForwardDelete, 0x4C), (kVK_End, 0x4D), (kVK_PageDown, 0x4E),
        (kVK_RightArrow, 0x4F), (kVK_LeftArrow, 0x50), (kVK_DownArrow, 0x51), (kVK_UpArrow, 0x52),
        (kVK_ANSI_KeypadEnter, 0x58), (kVK_ANSI_Keypad1, 0x59), (kVK_ANSI_Keypad0, 0x62),
    ]

    @Test(arguments: named)
    func namedKeys(_ code: Int, _ expected: UInt16) {
        #expect(usage(code) == expected)
    }

    @Test func functionKeys() {
        let first = [
            kVK_F1, kVK_F2, kVK_F3, kVK_F4, kVK_F5, kVK_F6, kVK_F7, kVK_F8, kVK_F9, kVK_F10, kVK_F11, kVK_F12,
        ]
        let second = [kVK_F13, kVK_F14, kVK_F15, kVK_F16, kVK_F17, kVK_F18, kVK_F19, kVK_F20]
        #expect(first.map(usage) == (0x3A...0x45).map { $0 })
        #expect(second.map(usage) == (0x68...0x6F).map { $0 })
    }

    @Test func keysAndFlagsAgreeOnModifiers() {
        let keys: [(Int, Int, NSEvent.ModifierFlags)] = [
            (kVK_Control, kVK_RightControl, .control), (kVK_Shift, kVK_RightShift, .shift),
            (kVK_Option, kVK_RightOption, .option), (kVK_Command, kVK_RightCommand, .command),
        ]
        for (index, (left, right, flag)) in keys.enumerated() {
            let expected = UInt16(0xE0 + index)
            #expect(usage(left) == expected)
            #expect(usage(right) == expected)
            #expect(HIDKeyMap.modifiers(flag) == [expected])
        }
    }

    @Test func modifiersCombineAndIgnoreTheRest() {
        #expect(HIDKeyMap.modifiers([]) == [])
        #expect(HIDKeyMap.modifiers([.command, .shift]) == [0xE1, 0xE3])
        #expect(HIDKeyMap.modifiers([.control, .shift, .option, .command]) == [0xE0, 0xE1, 0xE2, 0xE3])
        #expect(HIDKeyMap.modifiers([.capsLock, .function, .numericPad]) == [])
    }

    @Test func onlyModifiersAreModifiers() {
        let keys = (0...UInt16(0x7F)).filter { HIDKeyMap.usage(keyCode: $0).map(HIDKeyMap.isModifier) == true }
        #expect(keys.map(Int.init).sorted() == [
            kVK_RightCommand, kVK_Command, kVK_Shift, kVK_Option, kVK_Control, kVK_RightShift, kVK_RightOption,
            kVK_RightControl,
        ].sorted())
    }

    @Test func unknownKeysAreNotGuessed() {
        #expect(usage(kVK_Function) == nil)
        #expect(usage(kVK_VolumeUp) == nil)
        #expect(HIDKeyMap.usage(keyCode: 0x7F) == nil)
        #expect(HIDKeyMap.usage(keyCode: .max) == nil)
    }

    @Test func noTwoKeysShareAUsageExceptModifiers() {
        let usages = (0...UInt16(0x7F)).compactMap(HIDKeyMap.usage).filter { $0 < 0xE0 }
        #expect(Set(usages).count == usages.count)
    }
}
