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
 * Line-delimited JSON over a localhost TCP socket. Each connection sends one
 * request line and receives event lines until a `done` or `error` event.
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
                if (!type.equals("place")) {
                    write(out, PlaceJob.event("error", "message", "unknown request type `" + type + "`"));
                    return;
                }
                job = PlaceJob.fromJson(request);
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

    private static void write(Writer out, JsonObject event) throws IOException {
        out.write(event.toString());
        out.write('\n');
        out.flush();
    }
}
