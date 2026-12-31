package agentmobile;

import java.nio.charset.StandardCharsets;

/** What the host asks of the phone. Points are fractions of the picture. */
final class DeviceMessage extends BaseMessage {
    /** "x_y_finger_turn". Answered. */
    static final byte TOUCH_DOWN = 1;
    static final byte TOUCH_UP = 2;
    static final byte TOUCH_MOVE = 3;
    static final byte KEYCODE = 6;
    static final byte TOUCH_CANCEL = 19;
    /** Answered. */
    static final byte PASTE_TEXT = 20;
    static final byte TARGET = 21;
    static final byte BOUND_KEY = 22;
    static final byte BOUND_PASTE = 23;
    static final byte DRAFT = 24;
    static final byte VIRTUAL_ACTION = 25;
    static final byte VIRTUAL_DOWN = 26;
    static final byte VIRTUAL_REVOKE = 27;
    static final byte VIRTUAL_WAIT = 28;

    static DeviceMessage waiting(int turn) {
        return new DeviceMessage(VIRTUAL_WAIT, 0, Integer.toString(turn).getBytes(StandardCharsets.UTF_8));
    }

    private DeviceMessage(byte event, int seq, byte[] body) {
        super(DEVICE, event, seq, body);
    }

    /** One byte: 1 when it was done, 0 when nothing was done. */
    static DeviceMessage answer(BaseMessage request, boolean done) {
        return new DeviceMessage(request.event, request.seq, new byte[] {(byte) (done ? 1 : 0)});
    }

    static String text(BaseMessage message) {
        return new String(message.body, StandardCharsets.UTF_8);
    }
}
