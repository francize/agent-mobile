import XCTest

/// Turns one XCTest snapshot into the JSON of `getUITree`. The snapshot is read from memory: asking a live
/// `XCUIElement` for a single attribute captures the whole screen again.
enum ControlTree {
    static func encode(_ element: XCUIElementSnapshot) -> [String: Any] {
        let value = element.wholeValue.map { String(describing: $0).withoutHalves } ?? ""
        var info: [String: Any] = [
            "type": element.elementType.name,
            "rect": rect(element.frame),
            "identifier": element.identifier.withoutHalves,
            "label": element.label.withoutHalves,
            "value": value,
            "enabled": element.isEnabled,
            "visible": !element.frame.isEmpty,
            "selected": element.isSelected,
            "focused": element.hasKeyboard,
            "placeholder": element.placeholderValue?.withoutHalves ?? "",
        ]
        if element.elementType == .switch {
            info["checked"] = ["1", "true", "on"].contains(value.lowercased())
        }
        return ["elem_info": info, "children": element.children.map(encode)]
    }

    /// JSONSerialization raises an exception for a number that is not finite.
    private static func rect(_ frame: CGRect) -> [String: Double] {
        let sides = ["left": frame.origin.x, "top": frame.origin.y, "width": frame.width, "height": frame.height]
        return sides.mapValues { $0.isFinite ? Double($0) : 0 }
    }
}

private extension XCUIElement.ElementType {
    /// An imported enum has no names at run time: describing one prints `XCUIElementType(rawValue: 9)`.
    var name: String {
        switch self {
        case .any: return "Any"
        case .other: return "Other"
        case .application: return "Application"
        case .group: return "Group"
        case .window: return "Window"
        case .sheet: return "Sheet"
        case .drawer: return "Drawer"
        case .alert: return "Alert"
        case .dialog: return "Dialog"
        case .button: return "Button"
        case .radioButton: return "RadioButton"
        case .radioGroup: return "RadioGroup"
        case .checkBox: return "CheckBox"
        case .disclosureTriangle: return "DisclosureTriangle"
        case .popUpButton: return "PopUpButton"
        case .comboBox: return "ComboBox"
        case .menuButton: return "MenuButton"
        case .toolbarButton: return "ToolbarButton"
        case .popover: return "Popover"
        case .keyboard: return "Keyboard"
        case .key: return "Key"
        case .navigationBar: return "NavigationBar"
        case .tabBar: return "TabBar"
        case .tabGroup: return "TabGroup"
        case .toolbar: return "Toolbar"
        case .statusBar: return "StatusBar"
        case .table: return "Table"
        case .tableRow: return "TableRow"
        case .tableColumn: return "TableColumn"
        case .outline: return "Outline"
        case .outlineRow: return "OutlineRow"
        case .browser: return "Browser"
        case .collectionView: return "CollectionView"
        case .slider: return "Slider"
        case .pageIndicator: return "PageIndicator"
        case .progressIndicator: return "ProgressIndicator"
        case .activityIndicator: return "ActivityIndicator"
        case .segmentedControl: return "SegmentedControl"
        case .picker: return "Picker"
        case .pickerWheel: return "PickerWheel"
        case .switch: return "Switch"
        case .toggle: return "Toggle"
        case .link: return "Link"
        case .image: return "Image"
        case .icon: return "Icon"
        case .searchField: return "SearchField"
        case .scrollView: return "ScrollView"
        case .scrollBar: return "ScrollBar"
        case .staticText: return "StaticText"
        case .textField: return "TextField"
        case .secureTextField: return "SecureTextField"
        case .datePicker: return "DatePicker"
        case .textView: return "TextView"
        case .menu: return "Menu"
        case .menuItem: return "MenuItem"
        case .menuBar: return "MenuBar"
        case .menuBarItem: return "MenuBarItem"
        case .map: return "Map"
        case .webView: return "WebView"
        case .incrementArrow: return "IncrementArrow"
        case .decrementArrow: return "DecrementArrow"
        case .timeline: return "Timeline"
        case .ratingIndicator: return "RatingIndicator"
        case .valueIndicator: return "ValueIndicator"
        case .splitGroup: return "SplitGroup"
        case .splitter: return "Splitter"
        case .relevanceIndicator: return "RelevanceIndicator"
        case .colorWell: return "ColorWell"
        case .helpTag: return "HelpTag"
        case .matte: return "Matte"
        case .dockItem: return "DockItem"
        case .ruler: return "Ruler"
        case .rulerMarker: return "RulerMarker"
        case .grid: return "Grid"
        case .levelIndicator: return "LevelIndicator"
        case .cell: return "Cell"
        case .layoutArea: return "LayoutArea"
        case .layoutItem: return "LayoutItem"
        case .handle: return "Handle"
        case .stepper: return "Stepper"
        case .tab: return "Tab"
        case .touchBar: return "TouchBar"
        case .statusItem: return "StatusItem"
        @unknown default: return "Other"
        }
    }
}
