package dev.flang.link;

import com.google.gson.JsonObject;
import net.minecraft.client.DeltaTracker;
import net.minecraft.client.Minecraft;
import net.minecraft.client.gui.GuiGraphicsExtractor;

import java.util.concurrent.LinkedBlockingQueue;

/**
 * A `flang watch` connection: approved once, it keeps the player in dev mode
 * and places each set of changed templates the command sends, without asking
 * again. While it runs, a note in the bottom-right corner shows its status and
 * how to stop it. The command sets the status line; {@code /flang stop} or the
 * command exiting ends the session.
 */
final class WatchSession {
    final String source;
    final LinkedBlockingQueue<JsonObject> events = new LinkedBlockingQueue<>();
    volatile boolean closed;
    private volatile String status = "starting";
    private volatile boolean statusError;

    WatchSession(String source) {
        this.source = source;
    }

    void setStatus(String text, boolean error) {
        status = text;
        statusError = error;
    }

    /** Ends the session from the game's side; the connection closes after this event. */
    void stop(String reason) {
        events.add(PlaceJob.event("stopped", "message", reason));
    }

    private static final int MARGIN = 4;
    private static final int PAD = 3;

    /** The note in the bottom-right corner. */
    void render(GuiGraphicsExtractor g, DeltaTracker delta) {
        Minecraft mc = Minecraft.getInstance();
        var font = mc.font;
        String[] lines = {"flang watch: " + source, status, "/flang stop to stop watching"};
        int[] colors = {0xFF6BF08F, statusError ? 0xFFFF6B6B : 0xFFE0E0E0, 0xFF9A9A9A};
        int width = 0;
        for (String line : lines) width = Math.max(width, font.width(line));
        int lineHeight = font.lineHeight + 1;
        int height = lines.length * lineHeight - 1;
        int right = g.guiWidth() - MARGIN;
        int bottom = g.guiHeight() - MARGIN;
        g.fill(right - width - 2 * PAD, bottom - height - 2 * PAD, right, bottom, 0x90000000);
        for (int i = 0; i < lines.length; i++) {
            int x = right - PAD - font.width(lines[i]);
            int y = bottom - PAD - height + i * lineHeight;
            g.text(font, lines[i], x, y, colors[i], true);
        }
    }
}
