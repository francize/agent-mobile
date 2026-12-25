package agentmobile;

import android.media.MediaCodec;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;

/** One of the two pictures. `type` says which. */
final class ScreenMessage extends BaseMessage {
    static final byte ERROR = 0;
    static final byte DUMP_FORMAT = 2;
    static final byte FRAME = 3;
    static final byte START = 4;
    static final byte STOP = 6;
    static final byte REQUEST_KEY_FRAME = 12;

    private ScreenMessage(byte type, byte event, byte[] body) {
        super(type, event, 0, body);
    }

    static ScreenMessage format(byte type, ScreenMediaFormat format) {
        return new ScreenMessage(type, DUMP_FORMAT, format.dump());
    }

    static ScreenMessage error(byte type, String what) {
        return new ScreenMessage(type, ERROR, what.getBytes(StandardCharsets.UTF_8));
    }

    /** u8 flags, u64 time in microseconds, then the encoded bytes. */
    static ScreenMessage frame(byte type, ByteBuffer data, MediaCodec.BufferInfo info) {
        ByteBuffer body = ByteBuffer.allocate(9 + info.size).order(ByteOrder.LITTLE_ENDIAN);
        body.put((byte) info.flags).putLong(info.presentationTimeUs);
        data.position(info.offset).limit(info.offset + info.size);
        body.put(data);
        return new ScreenMessage(type, FRAME, body.array());
    }
}
