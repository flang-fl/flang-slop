package dev.flang.link;

import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import net.minecraft.client.Minecraft;

import java.io.BufferedReader;
import java.io.IOException;
import java.io.InputStreamReader;
import java.io.OutputStreamWriter;
import java.io.Writer;
import java.net.InetAddress;
import java.net.ServerSocket;
import java.net.Socket;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.TimeUnit;

/**
 * Line-delimited JSON over a localhost TCP socket. A `place` connection sends
 * one request line and receives event lines until a `done` or `error` event.
 * A `watch` connection stays open: after a `watching` event it sends `place`
 * and `status` lines, and receives the events of each placement, until either
 * side closes it (a `stopped` event comes first when the game ends it).
 */
final class LinkServer {
    private LinkServer() {}

    static void start(int port) {
        Thread thread = new Thread(() -> {
            try (ServerSocket server = new ServerSocket(port, 4, InetAddress.getLoopbackAddress())) {
                while (true) {
                    Socket socket = server.accept();
                    Thread handler = new Thread(() -> handle(socket), "flang-link connection");
                    handler.setDaemon(true);
                    handler.start();
                }
            } catch (IOException e) {
                FlangLink.LOG.error("flang link could not listen on port {}", port, e);
            }
        }, "flang-link server");
        thread.setDaemon(true);
        thread.start();
    }

    private static void handle(Socket socket) {
        try (socket;
             var in = new BufferedReader(new InputStreamReader(socket.getInputStream(), StandardCharsets.UTF_8));
             Writer out = new OutputStreamWriter(socket.getOutputStream(), StandardCharsets.UTF_8)) {
            String line = in.readLine();
            if (line == null) return;
            PlaceJob job;
            try {
                JsonObject request = JsonParser.parseString(line).getAsJsonObject();
                String type = request.has("type") ? request.get("type").getAsString() : "";
                if (type.equals("watch")) {
                    String source = request.has("source") ? request.get("source").getAsString() : "flang";
                    watch(socket, in, out, new WatchSession(source));
                    return;
                }
                if (!type.equals("place")) {
                    write(out, PlaceJob.event("error", "message", "unknown request type `" + type + "`"));
                    return;
                }
                job = PlaceJob.fromJson(request, new java.util.concurrent.LinkedBlockingQueue<>());
            } catch (RuntimeException e) {
                write(out, PlaceJob.event("error", "message", "bad request: " + e.getMessage()));
                return;
            }
            write(out, PlaceJob.event("progress", "message", "connected to flang link in Minecraft"));
            Minecraft.getInstance().execute(() -> FlangLink.offer(job));
            while (true) {
                JsonObject event = job.events.poll(1, TimeUnit.SECONDS);
                if (event == null) {
                    if (socket.isClosed()) {
                        job.disconnected = true;
                        return;
                    }
                    continue;
                }
                try {
                    write(out, event);
                } catch (IOException e) {
                    job.disconnected = true;
                    return;
                }
                String kind = event.get("event").getAsString();
                if (kind.equals("done") || kind.equals("error")) return;
            }
        } catch (IOException | InterruptedException e) {
            FlangLink.LOG.warn("flang link connection ended: {}", e.toString());
        }
    }

    private static void watch(Socket socket, BufferedReader in, Writer out, WatchSession session) throws IOException {
        Thread writer = new Thread(() -> {
            try {
                while (!session.closed) {
                    JsonObject event = session.events.poll(1, TimeUnit.SECONDS);
                    if (event == null) continue;
                    write(out, event);
                    if (event.get("event").getAsString().equals("stopped")) break;
                }
            } catch (IOException | InterruptedException e) {
                FlangLink.LOG.warn("flang watch connection ended: {}", e.toString());
            }
            // Unblocks the reader below.
            try { socket.close(); } catch (IOException ignored) {}
        }, "flang-link watch writer");
        writer.setDaemon(true);
        writer.start();
        Minecraft.getInstance().execute(() -> FlangLink.offerWatch(session));
        try {
            String line;
            while ((line = in.readLine()) != null) {
                try {
                    JsonObject request = JsonParser.parseString(line).getAsJsonObject();
                    String type = request.has("type") ? request.get("type").getAsString() : "";
                    switch (type) {
                        case "place" -> {
                            PlaceJob job = PlaceJob.fromJson(request, session.events);
                            job.watch = session;
                            Minecraft.getInstance().execute(() -> FlangLink.offer(job));
                        }
                        case "status" -> session.setStatus(request.get("text").getAsString(),
                                request.has("error") && request.get("error").getAsBoolean());
                        default -> session.events.add(PlaceJob.event("error", "message", "unknown request type `" + type + "`"));
                    }
                } catch (RuntimeException e) {
                    session.events.add(PlaceJob.event("error", "message", "bad request: " + e.getMessage()));
                }
            }
        } catch (IOException e) {
            // The socket was closed: by the command exiting, or by the writer after `stopped`.
        } finally {
            session.closed = true;
            Minecraft.getInstance().execute(() -> FlangLink.watchClosed(session));
        }
    }

    private static void write(Writer out, JsonObject event) throws IOException {
        out.write(event.toString());
        out.write('\n');
        out.flush();
    }
}
