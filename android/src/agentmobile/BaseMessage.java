package agentmobile;

/** u32 length, u8 type, u8 event, u32 seq, body. Little endian. The length counts from the type on. */
class BaseMessage {
    static final int HEAD_SIZE = 6;
    /** The host's sign of life. It has no answer. */
    static final byte CONNECT = 0;
    static final byte SCREEN = 1;
    static final byte DEVICE = 3;
    /** Skydive's own picture. Its events are those of SCREEN. */
    static final byte AGENT_SCREEN = 6;
    /** What is on the screen, as controls. See TreeMessage. */
    static final byte TREE = 7;

    final byte type;
    final byte event;
    final int seq;
    final byte[] body;

    BaseMessage(byte type, byte event, int seq, byte[] body) {
        this.type = type;
        this.event = event;
        this.seq = seq;
        this.body = body;
    }
}
