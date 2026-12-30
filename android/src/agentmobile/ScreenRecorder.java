package agentmobile;

import android.media.MediaCodec;
import android.os.Bundle;
import android.os.SystemClock;
import android.util.Log;
import android.view.Surface;
import java.nio.ByteBuffer;
import java.util.concurrent.atomic.AtomicBoolean;

/** Encodes the screen on a thread of its own: once for the window, and once more, smaller, for Skydive. */
final class ScreenRecorder implements Runnable {
    private static final long WAIT_US = 10_000;
    private static final long LOOK_MS = 50;
    /** An encoder with nothing new to encode ignores the request for a key frame. A new encoder begins with one. */
    private static final long KEY_FRAME_MS = 100;
    /** Skydive wants a picture now and then, also of a screen that does not change. */
    private static final long QUIET_MS = 1_000;
    private static final int TRIES = 3;

    private final byte type;
    private final boolean agent;
    private final RecordClient client;
    private final Input input;
    /** Counts the starts, so that a stop and a start in one moment are still a new picture. */
    private volatile int starts;
    private volatile boolean wanted;
    private final AtomicBoolean keyFrame = new AtomicBoolean();

    ScreenRecorder(byte type, RecordClient client, Input input) {
        this.type = type;
        this.agent = type == BaseMessage.AGENT_SCREEN;
        this.client = client;
        this.input = input;
        new Thread(this, agent ? "agent" : "screen").start();
    }

    synchronized void start() {
        starts++;
        wanted = true;
        notifyAll();
    }

    synchronized void stop() {
        wanted = false;
    }

    void requestKeyFrame() {
        keyFrame.set(true);
    }

    @Override
    public void run() {
        while (true) {
            int start = awaitStart();
            int failed = 0;
            while (failed < TRIES && goesOn(start)) {
                try {
                    record(start);
                    failed = 0;
                } catch (Exception e) {
                    failed++;
                    Log.w(Agent.TAG, "encoder, try " + failed, e);
                    SystemClock.sleep(200);
                }
            }
            if (failed < TRIES) continue;
            client.write(ScreenMessage.error(type, "the screen cannot be encoded"));
            // Without its picture Skydive ends. The window goes on.
            if (!agent) client.close();
            giveUp(start);
        }
    }

    private synchronized int awaitStart() {
        while (!wanted) {
            try {
                wait();
            } catch (InterruptedException e) {
                throw new IllegalStateException(e);
            }
        }
        return starts;
    }

    private synchronized void giveUp(int start) {
        if (start == starts) wanted = false;
    }

    private boolean goesOn(int start) {
        return wanted && start == starts;
    }

    /** Returns when the screen has turned or changed its size, or when a new encoder is due. */
    private void record(int start) throws Exception {
        Screen screen = input.show();
        ScreenMediaFormat format = new ScreenMediaFormat(screen, agent);
        MediaCodec codec = MediaCodec.createEncoderByType(ScreenMediaFormat.MIME);
        Surface surface = null;
        Mirror mirror = null;
        try {
            codec.configure(format.create(), null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
            surface = codec.createInputSurface();
            codec.start();
            mirror = Mirror.open(surface, screen, format.width, format.height);
            Log.i(Agent.TAG, (agent ? "agent" : "screen") + " by " + mirror.path() + " with " + format.width + "x"
                    + format.height + " turn " + screen.turn);
            client.write(ScreenMessage.format(type, format));
            encode(codec, screen, start, surface, format);
        } finally {
            if (mirror != null) mirror.close();
            codec.release();
            if (surface != null) surface.release();
        }
    }

    private void encode(MediaCodec codec, Screen screen, int start, Surface surface, ScreenMediaFormat format) throws Exception {
        MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
        long looked = SystemClock.uptimeMillis();
        long wrote = looked;
        long asked = 0;
        long drawn = looked;
        boolean begun = false;
        while (goesOn(start)) {
            long now = SystemClock.uptimeMillis();
            // The first frame is a key frame anyway. A request is asked for only once, so none may get lost.
            if (keyFrame.getAndSet(false) && begun) {
                if (asked == 0) asked = now;
                Bundle request = new Bundle();
                request.putInt(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0);
                codec.setParameters(request);
            }
            if (asked != 0 && now - asked > KEY_FRAME_MS) return;
            if (agent && now - wrote > QUIET_MS) return;
            if (screen.home && now - drawn >= 400) {
                Desktop.draw(surface, format.width, format.height, screen);
                drawn = now;
            }
            if (now - looked >= LOOK_MS) {
                looked = now;
                if (!Screen.now().same(screen)) return;
            }
            int index = codec.dequeueOutputBuffer(info, WAIT_US);
            if (index < 0) continue;
            ByteBuffer data = codec.getOutputBuffer(index);
            if (agent && screen.displayId != 0 && !Desktop.canShare(screen)) {
                codec.releaseOutputBuffer(index, false);
                if (!Screen.now().same(screen)) return;
                throw new IllegalStateException("unverified sharing target");
            }
            if (info.size > 0 && data != null) client.write(ScreenMessage.frame(type, data, info));
            codec.releaseOutputBuffer(index, false);
            wrote = now;
            if ((info.flags & MediaCodec.BUFFER_FLAG_KEY_FRAME) == 0) continue;
            begun = true;
            asked = 0;
        }
    }
}
