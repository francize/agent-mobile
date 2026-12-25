package org.json;

import java.util.LinkedHashMap;
import java.util.Map;
import java.util.StringJoiner;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** Flat objects without escaped letters are enough here. */
public class JSONObject {
    private static final Pattern ENTRY = Pattern.compile("\"(\\w+)\":(\"([^\"]*)\"|[^,}\"]+)");
    private final Map<String, Object> values = new LinkedHashMap<>();

    public JSONObject() {}

    public JSONObject(String text) throws JSONException {
        // As on Android, the message repeats all of the text.
        if (!text.startsWith("{") || !text.endsWith("}")) throw new JSONException("no object in " + text);
        Matcher entry = ENTRY.matcher(text);
        while (entry.find()) values.put(entry.group(1), entry.group(3) != null ? entry.group(3) : entry.group(2));
    }

    /** null takes the name out. */
    public JSONObject put(String name, Object value) {
        if (value == null) values.remove(name);
        else values.put(name, value instanceof String ? quote((String) value) : value);
        return this;
    }

    public JSONObject put(String name, long value) {
        return put(name, (Object) value);
    }

    public JSONObject put(String name, boolean value) {
        return put(name, (Object) value);
    }

    public boolean has(String name) {
        return values.containsKey(name);
    }

    public String getString(String name) throws JSONException {
        if (!has(name)) throw new JSONException("No value for " + name);
        return values.get(name).toString();
    }

    public int getInt(String name) throws JSONException {
        return Integer.parseInt(getString(name));
    }

    public long getLong(String name) throws JSONException {
        return Long.parseLong(getString(name));
    }

    public boolean getBoolean(String name) throws JSONException {
        return Boolean.parseBoolean(getString(name));
    }

    public static String quote(String text) {
        return "\"" + text.replace("\\", "\\\\").replace("\"", "\\\"") + "\"";
    }

    @Override
    public String toString() {
        StringJoiner entries = new StringJoiner(",", "{", "}");
        values.forEach((name, value) -> entries.add(quote(name) + ":" + value));
        return entries.toString();
    }
}
