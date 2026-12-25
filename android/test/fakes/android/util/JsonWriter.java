package android.util;

import java.io.IOException;
import java.io.Writer;

/** Only what is used here. */
public class JsonWriter {
    private final Writer out;
    /** What comes next needs a comma before it. */
    private boolean comma;

    public JsonWriter(Writer out) {
        this.out = out;
    }

    public JsonWriter beginObject() throws IOException {
        return put("{", false);
    }

    public JsonWriter endObject() throws IOException {
        comma = false;
        return put("}", true);
    }

    public JsonWriter beginArray() throws IOException {
        return put("[", false);
    }

    public JsonWriter endArray() throws IOException {
        comma = false;
        return put("]", true);
    }

    public JsonWriter name(String name) throws IOException {
        return put(quote(name) + ":", false);
    }

    public JsonWriter value(String value) throws IOException {
        return put(quote(value), true);
    }

    public JsonWriter value(long value) throws IOException {
        return put("" + value, true);
    }

    public JsonWriter value(boolean value) throws IOException {
        return put("" + value, true);
    }

    private JsonWriter put(String text, boolean ends) throws IOException {
        out.write((comma ? "," : "") + text);
        comma = ends;
        return this;
    }

    private static String quote(String text) {
        return "\"" + text.replace("\\", "\\\\").replace("\"", "\\\"").replace("\n", "\\n") + "\"";
    }
}
