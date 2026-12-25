package agentmobile;

/** What kind of control it is. The host knows the same names in lower case. */
enum Role {
    BUTTON, SWITCH, CHECKBOX, RADIO, TAB, LINK, TEXT_FIELD, TEXT, IMAGE, SLIDER, PROGRESS, LIST, CELL, WEB_VIEW,
    KEYBOARD, OTHER;

    /**
     * type: name of the class. web: the role that Chrome gives to a control of a page, else null.
     * list, row: the app says that it is a collection, or one thing in it.
     */
    static Role of(String type, String web, boolean editable, boolean checkable, boolean list, boolean row) {
        if (editable) return TEXT_FIELD;
        if (web != null) return ofPage(web);
        String name = type.substring(Math.max(type.lastIndexOf('.'), type.lastIndexOf('$')) + 1);
        Role role = ofClass(name);
        if (row && (role == OTHER || role == TEXT)) return CELL;
        // Compose has no class for a switch. It only says that it can be on or off.
        if (role == OTHER && checkable) return SWITCH;
        // Pages and rows of tabs call themselves collections too.
        if (role == OTHER && list && !name.equals("ViewPager") && !name.equals("HorizontalScrollView")) return LIST;
        return role;
    }

    /** Widgets of an app report the class of Android that they behave like. */
    private static Role ofClass(String name) {
        switch (name) {
            case "Button":
            case "ImageButton":
            case "FloatingActionButton":
            case "Spinner":
                return BUTTON;
            case "Switch":
            case "SwitchCompat":
            case "ToggleButton":
                return SWITCH;
            case "CheckBox":
            case "CheckedTextView":
                return CHECKBOX;
            case "RadioButton":
                return RADIO;
            case "Tab":
                return TAB;
            case "EditText":
            case "AutoCompleteTextView":
            case "MultiAutoCompleteTextView":
                return TEXT_FIELD;
            case "TextView":
            case "Chronometer":
            case "TextClock":
                return TEXT;
            case "ImageView":
                return IMAGE;
            case "SeekBar":
            case "RatingBar":
                return SLIDER;
            case "ProgressBar":
                return PROGRESS;
            case "ListView":
            case "GridView":
            case "ExpandableListView":
            case "RecyclerView":
                return LIST;
            case "WebView":
                return WEB_VIEW;
            default:
                return OTHER;
        }
    }

    private static Role ofPage(String web) {
        switch (web) {
            case "button":
            case "popUpButton":
            case "comboBoxSelect":
            case "menuItem":
                return BUTTON;
            case "switch":
            case "toggleButton":
                return SWITCH;
            case "checkBox":
            case "menuItemCheckBox":
                return CHECKBOX;
            case "radioButton":
            case "menuItemRadio":
                return RADIO;
            case "tab":
                return TAB;
            case "link":
                return LINK;
            case "textField":
            case "textFieldWithComboBox":
            case "searchBox":
                return TEXT_FIELD;
            case "staticText":
            case "heading":
            case "paragraph":
            case "labelText":
                return TEXT;
            case "image":
                return IMAGE;
            case "slider":
                return SLIDER;
            case "progressIndicator":
                return PROGRESS;
            case "list":
            case "listBox":
                return LIST;
            case "listItem":
            case "listBoxOption":
                return CELL;
            case "rootWebArea":
                return WEB_VIEW;
            default:
                return OTHER;
        }
    }
}
