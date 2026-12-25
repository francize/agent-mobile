import Foundation

/// A message of the program on an Android phone, as the helper passes it on:
/// u32 length, u8 type, u8 event, u32 seq, body. Little endian. The length counts from the type on.
enum AndroidPacket: Equatable {
    /// The size of the frames that follow, and which turn of the phone they show.
    case format(width: Int, height: Int, turn: Int)
    case frame(isKey: Bool, data: Data)
    /// Nothing the app needs.
    case other

    static let lengthSize = 4
    static let longest = 16 * 1024 * 1024
    private static let head = 6
    private static let screen: UInt8 = 1

    /// Of what follows the length. Nil: this is not our stream.
    static func length(_ bytes: Data) -> Int? {
        let length = number(bytes, 0, 4)
        return (head...longest).contains(length) ? length : nil
    }

    init(_ message: Data) {
        let body = message.dropFirst(Self.head)
        guard message.first == Self.screen else { self = .other; return }
        switch Self.number(message, 1, 1) {
        case 2 where body.count >= 13:
            self = .format(width: Self.number(body, 9, 2), height: Self.number(body, 11, 2), turn: Self.number(body, 5, 3))
        case 3 where body.count >= 9:
            self = .frame(isKey: Self.number(body, 0, 1) & 1 != 0, data: Data(body.dropFirst(9)))
        default: self = .other
        }
    }

    private static func number(_ data: Data, _ offset: Int, _ size: Int) -> Int {
        data.dropFirst(offset).prefix(size).reversed().reduce(0) { $0 << 8 | Int($1) }
    }
}
