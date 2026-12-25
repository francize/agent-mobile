package android.os;

import java.util.HashMap;
import java.util.Map;

public class Bundle {
    private final Map<String, CharSequence> values = new HashMap<>();

    public void putCharSequence(String key, CharSequence value) {
        values.put(key, value);
    }

    public void putInt(String key, int value) {
        values.put(key, String.valueOf(value));
    }

    public int getInt(String key) {
        return Integer.parseInt(values.get(key).toString());
    }

    public CharSequence getCharSequence(String key) {
        return values.get(key);
    }
}
