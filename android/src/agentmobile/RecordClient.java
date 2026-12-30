package agentmobile;

import android.net.LocalSocket;
import android.os.SystemClock;
import android.util.Log;
import java.io.DataInputStream;
import java.io.IOException;
import java.io.OutputStream;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;

/** The connection. One thread reads here, everyone writes. */
final class RecordClient {
    /** The host pings four times a second. */
    private static final long LOOK_MS = 250;
    private static final long LEASE_MS = 1_000;
    private static final long GONE_MS = 10_000;
    private static final int LONGEST = 64 * 1024;

    private final LocalSocket socket;
    private final OutputStream out;
    private final Input input;
    private final Clipboard clipboard;
    private final ScreenRecorder window;
    private final ScreenRecorder agent;
    private final TreeReader tree;
    private final java.util.concurrent.atomic.AtomicBoolean editing = new java.util.concurrent.atomic.AtomicBoolean();
    private volatile long heard = SystemClock.uptimeMillis();

    RecordClient(LocalSocket socket, Input input, Clipboard clipboard) throws IOException {
        this.socket = socket;
        this.out = socket.getOutputStream();
        this.input = input;
        this.clipboard = clipboard;
        window = new ScreenRecorder(BaseMessage.SCREEN, this, input);
        agent = new ScreenRecorder(BaseMessage.AGENT_SCREEN, this, input);
        tree = new TreeReader(this, input);
    }

    /** Returns when the host is gone, with no finger left down. */
    void run() {
        Thread lease = new Thread(this::watchLease, "lease");
        lease.setDaemon(true);
        lease.start();
        window.start();
        try {
            DataInputStream in = new DataInputStream(socket.getInputStream());
            while (true) {
                BaseMessage message = read(in);
                heard = SystemClock.uptimeMillis();
                handle(message);
            }
        } catch (Exception e) {
            Log.i(Agent.TAG, "connection ended: " + e);
        } finally {
            Desktop.interrupt();
            input.cancel();
        }
    }

    /** A sleeping Mac or a stuck host sends no end of file. */
    private void watchLease() {
        while (true) {
            SystemClock.sleep(LOOK_MS);
            long silent = SystemClock.uptimeMillis() - heard;
            if (silent > LEASE_MS) { Desktop.interrupt(); input.cancel(); }
            if (silent > GONE_MS) Agent.quit("the host went silent", null);
        }
    }

    private static BaseMessage read(DataInputStream in) throws IOException {
        int length = Integer.reverseBytes(in.readInt());
        if (length < BaseMessage.HEAD_SIZE || length > LONGEST) throw new IOException("bad length " + length);
        byte type = in.readByte();
        byte event = in.readByte();
        int seq = Integer.reverseBytes(in.readInt());
        byte[] body = new byte[length - BaseMessage.HEAD_SIZE];
        in.readFully(body);
        return new BaseMessage(type, event, seq, body);
    }

    private void handle(BaseMessage message) throws ReflectiveOperationException {
        switch (message.type) {
            case BaseMessage.CONNECT:
                break;
            case BaseMessage.SCREEN:
                picture(window, message.event);
                break;
            case BaseMessage.AGENT_SCREEN:
                if (message.event == ScreenMessage.STOP) Desktop.interrupt();
                picture(agent, message.event);
                break;
            case BaseMessage.DEVICE:
                device(message);
                break;
            case BaseMessage.TREE:
                tree.ask(message);
                break;
            default:
                Log.w(Agent.TAG, "unknown type " + message.type);
        }
    }

    private static void picture(ScreenRecorder recorder, byte event) {
        if (event == ScreenMessage.START) recorder.start();
        if (event == ScreenMessage.STOP) recorder.stop();
        if (event == ScreenMessage.REQUEST_KEY_FRAME) recorder.requestKeyFrame();
    }

    private void device(BaseMessage message) throws ReflectiveOperationException {
        switch (message.event) {
            case DeviceMessage.VIRTUAL_REVOKE:
                Desktop.interrupt();
                break;
            case DeviceMessage.VIRTUAL_ACTION:
            case DeviceMessage.DRAFT:
            case DeviceMessage.TARGET:
                String[] parts = DeviceMessage.text(message).split(":", 2);
                int seen = Integer.parseInt(parts[0]);
                boolean local = message.event == DeviceMessage.TARGET;
                boolean outside = message.event == DeviceMessage.VIRTUAL_ACTION;
                if (outside && !parts[1].startsWith("write:")) {
                    boolean ok = input.virtualAction(seen, parts[1]);
                    write(DeviceMessage.answer(message, ok));
                    break;
                }
                Screen screen = input.draft(seen);
                if (screen != null && (!local || parts[1].startsWith("write:"))) {
                    DraftFocus focus = Desktop.focus(screen);
                    if (focus == null || !editing.compareAndSet(false, true)) {
                        write(DeviceMessage.answer(message, false));
                        break;
                    }
                    String text = local || outside ? parts[1].substring(6) : parts[1];
                    new Thread(() -> {
                        boolean ok = focus.write(text, local || outside, () -> Desktop.current(screen)
                                && SystemClock.uptimeMillis() - heard < LEASE_MS);
                        if (local) Desktop.written(screen, ok);
                        editing.set(false);
                        write(DeviceMessage.answer(message, ok));
                    }, "draft").start();
                    break;
                }
                if (!local) { write(DeviceMessage.answer(message, false)); break; }
                Desktop.interrupt();
                write(DeviceMessage.answer(message, input.select(seen, parts[1])));
                break;
            case DeviceMessage.TOUCH_CANCEL:
                Desktop.interrupt();
                input.cancel();
                break;
            case DeviceMessage.BOUND_KEY:
            case DeviceMessage.BOUND_PASTE:
                String[] bound = DeviceMessage.text(message).split(":", 2);
                boolean current = input.mainInput(Integer.parseInt(bound[0]));
                if (message.event == DeviceMessage.BOUND_PASTE)
                    write(DeviceMessage.answer(message, current && clipboard.paste(bound[1])));
                else if (current) input.key(Integer.parseInt(bound[1]));
                break;
            case DeviceMessage.KEYCODE:
                if (input.mainInput(-1)) input.key(Integer.parseInt(DeviceMessage.text(message)));
                break;
            case DeviceMessage.PASTE_TEXT:
                write(DeviceMessage.answer(message, input.mainInput(-1) && clipboard.paste(DeviceMessage.text(message))));
                break;
            case DeviceMessage.VIRTUAL_DOWN:
            case DeviceMessage.TOUCH_DOWN:
            case DeviceMessage.TOUCH_MOVE:
            case DeviceMessage.TOUCH_UP:
                touch(message);
                break;
            default:
                Log.w(Agent.TAG, "unknown event " + message.event);
        }
    }

    private void touch(BaseMessage message) throws ReflectiveOperationException {
        String[] parts = DeviceMessage.text(message).split("_");
        float x = Float.parseFloat(parts[0]);
        float y = Float.parseFloat(parts[1]);
        if (message.event == DeviceMessage.TOUCH_MOVE) {
            input.touchMove(x, y);
        } else if (message.event == DeviceMessage.TOUCH_UP) {
            input.touchUp(x, y);
        } else {
            write(DeviceMessage.answer(message, input.touchDown(Integer.parseInt(parts[3]), x, y, message.seq != 0, message.event == DeviceMessage.VIRTUAL_DOWN)));
        }
    }

    /** A host that left is noticed by the reading thread, which then ends the process. */
    synchronized void write(BaseMessage message) {
        ByteBuffer head = ByteBuffer.allocate(4 + BaseMessage.HEAD_SIZE).order(ByteOrder.LITTLE_ENDIAN);
        head.putInt(BaseMessage.HEAD_SIZE + message.body.length).put(message.type).put(message.event);
        head.putInt(message.seq);
        try {
            out.write(head.array());
            out.write(message.body);
        } catch (IOException e) {
            close();
        }
    }

    /** Ends the reading thread. */
    void close() {
        try {
            socket.shutdownInput();
            socket.close();
        } catch (IOException ignored) {
            // Already closed.
        }
    }
}
