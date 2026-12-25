import Foundation
import IOKit

/// Serial numbers of the Android phones on USB that have debugging turned on. macOS lists them by itself,
/// so this needs no adb and sends nothing to the phone.
@MainActor
public final class AndroidUSB {
    /// The interface that adb talks to.
    private static let properties = ["bInterfaceClass": 0xFF, "bInterfaceSubClass": 0x42, "bInterfaceProtocol": 1]

    private let onChange: @MainActor (Set<String>) -> Void
    private let port: IONotificationPortRef
    private var iterators: [io_iterator_t] = []
    /// By registry entry. A phone that restarts its USB is there twice for a moment.
    private var phones: [UInt64: String] = [:]

    /// Reports what is plugged in now, if anything, and then every change.
    public init(onChange: @escaping @MainActor (Set<String>) -> Void) {
        self.onChange = onChange
        port = IONotificationPortCreate(kIOMainPortDefault)
        IONotificationPortSetDispatchQueue(port, .main)
        watch(kIOFirstMatchNotification) { context, iterator in
            MainActor.assumeIsolated { AndroidUSB.from(context).attached(iterator) }
        }
        watch(kIOTerminatedNotification) { context, iterator in
            MainActor.assumeIsolated { AndroidUSB.from(context).detached(iterator) }
        }
    }

    deinit {
        IONotificationPortDestroy(port)
        iterators.forEach { IOObjectRelease($0) }
    }

    private static func from(_ context: UnsafeMutableRawPointer?) -> AndroidUSB {
        Unmanaged<AndroidUSB>.fromOpaque(context!).takeUnretainedValue()
    }

    private func watch(_ event: String, callback: @escaping IOServiceMatchingCallback) {
        let matching = [kIOProviderClassKey: "IOUSBHostInterface", kIOPropertyMatchKey: Self.properties] as [String: Any]
        var iterator: io_iterator_t = 0
        let context = Unmanaged.passUnretained(self).toOpaque()
        guard IOServiceAddMatchingNotification(port, event, matching as CFDictionary, callback, context, &iterator)
                == KERN_SUCCESS else { return }
        iterators.append(iterator)
        // Reading the iterator to its end also arms the notification.
        callback(context, iterator)
    }

    private func attached(_ iterator: io_iterator_t) {
        change(iterator) { id, entry in
            let parents = IOOptionBits(kIORegistryIterateRecursively | kIORegistryIterateParents)
            phones[id] = IORegistryEntrySearchCFProperty(entry, kIOServicePlane, "USB Serial Number" as CFString,
                                                         nil, parents) as? String
        }
    }

    private func detached(_ iterator: io_iterator_t) {
        change(iterator) { id, _ in phones[id] = nil }
    }

    private func change(_ iterator: io_iterator_t, with body: (UInt64, io_registry_entry_t) -> Void) {
        let before = Set(phones.values)
        while case let entry = IOIteratorNext(iterator), entry != 0 {
            var id: UInt64 = 0
            if IORegistryEntryGetRegistryEntryID(entry, &id) == KERN_SUCCESS { body(id, entry) }
            IOObjectRelease(entry)
        }
        let now = Set(phones.values)
        if now != before { onChange(now) }
    }
}
