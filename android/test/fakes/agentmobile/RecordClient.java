package agentmobile;

import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.List;

/** Keeps what the host would get. */
final class RecordClient {
    final List<String> wrote = new ArrayList<>();

    void write(BaseMessage message) {
        String body = new String(message.body, StandardCharsets.UTF_8);
        wrote.add(message.type + " " + message.event + " " + message.seq + " " + body);
    }
}
