package agentmobile;

import java.nio.ByteBuffer;

/** A local change detector for the fixed 900x1600 WeChat display. No pixels or text retained. */
final class DraftView {
    private static final int BAND = 40;
    private final long[] rows = new long[1600 / BAND];
    final long title;
    final long composer;
    final boolean send;

    DraftView(ByteBuffer data, int stride) {
        long hash = 1;
        boolean contrast = false;
        int first = data.getInt(24 * stride + 124 * 4);
        for (int y = 24; y < 100; y += 3) {
            for (int x = 124; x < 776; x += 3) {
                int pixel = data.getInt(y * stride + x * 4);
                if (pixel != first) contrast = true;
                hash = hash * 31 + pixel;
            }
        }
        title = contrast ? hash : 0;
        for (int y = 0; y < 1460; y += 5) {
            long row = rows[y / BAND];
            for (int x = 12; x < 890; x += 5)
                row = row * 31 + data.getInt(y * stride + x * 4);
            rows[y / BAND] = row;
        }
        // WeChat animates the emoji and plus buttons. Compare the field itself, and
        // check the send button separately. A blinking caret is not a text change.
        long bottom = 1;
        for (int y = 1480; y < 1572; y += 2) {
            for (int x = 140; x < 611; x += 2) {
                int i = y * stride + x * 4;
                int red = data.get(i) & 255, green = data.get(i + 1) & 255;
                int background = data.get(y * stride + 141 * 4) & 255;
                int ink = green > red + 30 ? 0 : Math.abs(green - background) / 48;
                bottom = bottom * 31 + ink;
            }
        }
        composer = bottom;
        int button = 1524 * stride + 767 * 4;
        send = (data.get(button) & 255) < 85 && (data.get(button + 1) & 255) > 125;
    }

    boolean sameTarget(DraftView next, float y) {
        if (next == null || title == 0 || title != next.title) return false;
        if (y >= .91f) return composer == next.composer && send == next.send;
        int center = (int) (y * rows.length);
        for (int i = Math.max(0, center - 2); i <= Math.min(rows.length - 1, center + 2); i++)
            if (rows[i] != next.rows[i]) return false;
        return true;
    }
}
