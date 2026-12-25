package agentmobile;

import android.media.MediaCodecInfo;
import android.media.MediaFormat;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;

/** The picture sent for one screen: its size and how it is encoded. */
final class ScreenMediaFormat {
    static final String MIME = "video/avc";
    private static final int BLOCK = 16;
    /** The most that H.264 level 3.1 allows, which is what Skydive's connection agrees on. */
    private static final int LEVEL_31_BLOCKS = 3600;

    final Screen screen;
    final int width;
    final int height;
    private final boolean agent;
    private final int frameRate;
    private final int bitRate;
    private final int keyFrameSeconds;
    /** The system repeats a picture that does not change after this time, and gives up after ten times. */
    private final long repeatUs;

    ScreenMediaFormat(Screen screen, boolean agent) {
        this.screen = screen;
        this.agent = agent;
        frameRate = agent ? 30 : 60;
        bitRate = agent ? 2_500_000 : 8_000_000;
        keyFrameSeconds = agent ? 1 : 10;
        repeatUs = agent ? 500_000 : 100_000;
        double scale = agent
                ? 1056.0 / Math.max(screen.width, screen.height)
                : 720.0 / Math.min(screen.width, screen.height);
        scale = Math.min(1, scale);
        while (agent && blocks(screen.width * scale) * blocks(screen.height * scale) > LEVEL_31_BLOCKS) scale *= 0.98;
        width = blocks(screen.width * scale) * BLOCK;
        height = blocks(screen.height * scale) * BLOCK;
    }

    /** Encoders want whole blocks. */
    private static int blocks(double pixels) {
        return Math.max(1, (int) Math.round(pixels / BLOCK));
    }

    MediaFormat create() {
        MediaFormat format = MediaFormat.createVideoFormat(MIME, width, height);
        format.setInteger(MediaFormat.KEY_BIT_RATE, bitRate);
        format.setInteger(MediaFormat.KEY_FRAME_RATE, frameRate);
        format.setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface);
        format.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, keyFrameSeconds);
        format.setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, repeatUs);
        format.setFloat("max-fps-to-encoder", frameRate);
        if (agent) {
            // Always both: some encoders refuse a profile without a level.
            format.setInteger(MediaFormat.KEY_PROFILE, MediaCodecInfo.CodecProfileLevel.AVCProfileBaseline);
            format.setInteger(MediaFormat.KEY_LEVEL, MediaCodecInfo.CodecProfileLevel.AVCLevel31);
        }
        return format;
    }

    /** 32 bytes. Bytes 5 to 7 were reserved. They hold `turn`. */
    byte[] dump() {
        ByteBuffer body = ByteBuffer.allocate(32).order(ByteOrder.LITTLE_ENDIAN);
        body.putShort(0, (short) screen.width).putShort(2, (short) screen.height).put(4, (byte) screen.rotation);
        body.put(5, (byte) screen.turn).put(6, (byte) (screen.turn >> 8)).put(7, (byte) (screen.turn >> 16));
        body.putShort(9, (short) width).putShort(11, (short) height);
        body.put(15, (byte) keyFrameSeconds).putInt(18, bitRate);
        return body.array();
    }
}
