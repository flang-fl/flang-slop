package dev.flang.link;

import com.mojang.brigadier.arguments.IntegerArgumentType;
import net.fabricmc.api.ClientModInitializer;
import net.fabricmc.fabric.api.client.command.v2.ClientCommands;
import net.fabricmc.fabric.api.client.command.v2.ClientCommandRegistrationCallback;
import net.fabricmc.fabric.api.client.event.lifecycle.v1.ClientTickEvents;
import net.fabricmc.fabric.api.client.message.v1.ClientReceiveMessageEvents;
import net.fabricmc.fabric.api.client.networking.v1.ClientPlayConnectionEvents;
import net.fabricmc.fabric.api.client.rendering.v1.hud.HudElementRegistry;
import net.minecraft.ChatFormatting;
import net.minecraft.client.Minecraft;
import net.minecraft.network.chat.ClickEvent;
import net.minecraft.network.chat.Component;
import net.minecraft.network.chat.MutableComponent;
import net.minecraft.network.chat.Style;
import net.minecraft.resources.Identifier;
import org.slf4j.Logger;
import org.slf4j.LoggerFactory;

/**
 * Client entry point. Listens on {@value #PORT} for placement requests from
 * `flang build --place`, asks the player to approve each one, and runs the
 * approved {@link PlaceJob} on the client tick.
 */
public final class FlangLink implements ClientModInitializer {
    public static final Logger LOG = LoggerFactory.getLogger("flang-link");
    public static final int PORT = 31376;

    static final DevArea DEV = new DevArea();
    private static PlaceJob pending;
    private static int pendingTicks;
    private static PlaceJob active;
    /** A `flang watch` waiting for approval, and the one running. */
    private static WatchSession pendingWatch;
    private static WatchSession watch;
    /** Accept requests without asking until the game restarts. */
    private static boolean trusted;

    @Override
    public void onInitializeClient() {
        LinkServer.start(PORT);
        ClientTickEvents.END_CLIENT_TICK.register(FlangLink::tick);
        ClientReceiveMessageEvents.GAME.register((message, overlay) -> {
            if (!overlay) onSystemMessage(message.getString());
        });
        HudElementRegistry.addLast(Identifier.fromNamespaceAndPath("flang-link", "watch"), (graphics, delta) -> {
            if (watch != null) watch.render(graphics, delta);
        });
        ClientPlayConnectionEvents.DISCONNECT.register((handler, client) -> {
            DEV.reset();
            if (pendingWatch != null) pendingWatch.stop("disconnected from the server");
            pendingWatch = null;
            if (watch != null) watch.stop("disconnected from the server");
            watch = null;
            if (active != null) active.fail("disconnected from the server");
            if (pending != null) pending.fail("disconnected from the server");
            active = null;
            pending = null;
        });
        ClientCommandRegistrationCallback.EVENT.register((dispatcher, registries) -> dispatcher.register(
                ClientCommands.literal("flang")
                        .then(ClientCommands.literal("accept").executes(c -> { accept(); return 1; }))
                        .then(ClientCommands.literal("cancel").executes(c -> { cancel(); return 1; }))
                        .then(ClientCommands.literal("stop").executes(c -> { stopWatch(); return 1; }))
                        .then(ClientCommands.literal("trust").executes(c -> {
                            trusted = true;
                            say(Component.literal("Placement requests are accepted without asking until you restart the game."));
                            if (pending != null || pendingWatch != null) accept();
                            return 1;
                        }))
                        .then(ClientCommands.literal("untrust").executes(c -> {
                            trusted = false;
                            say(Component.literal("Placement requests need /flang accept again."));
                            return 1;
                        }))
                        .then(ClientCommands.literal("status").executes(c -> { status(); return 1; }))
                        .then(ClientCommands.literal("width")
                                .then(ClientCommands.argument("blocks", IntegerArgumentType.integer(5, 300)).executes(c -> {
                                    DEV.codeWidth = IntegerArgumentType.getInteger(c, "blocks");
                                    say(Component.literal("Code area width set to " + DEV.codeWidth + " blocks."));
                                    return 1;
                                })))
        ));
        LOG.info("flang link listening on 127.0.0.1:{}", PORT);
    }

    /** Called on the client thread by {@link LinkServer} for each request. */
    static void offer(PlaceJob job) {
        if (job.watch != null) {
            // Approved with its session.
            if (watch != job.watch) {
                job.fail("the watch session has ended");
            } else if (active != null) {
                job.fail("another placement is already in progress");
            } else {
                start(job);
            }
            return;
        }
        if (active != null || pending != null) {
            job.fail("another placement is already in progress");
            return;
        }
        if (Minecraft.getInstance().player == null) {
            job.fail("not in a world");
            return;
        }
        if (trusted) {
            start(job);
            return;
        }
        pending = job;
        pendingTicks = 0;
        job.progress("waiting for approval in game (/flang accept)");
        MutableComponent ask = Component.literal(job.source + " wants to place " + job.templates.size() + " template(s)"
                + (job.replace ? ", replacing lines with the same name. " : ". "));
        ask.append(button("[Accept]", "/flang accept", ChatFormatting.GREEN));
        ask.append(" ");
        ask.append(button("[Always this session]", "/flang trust", ChatFormatting.AQUA));
        ask.append(" ");
        ask.append(button("[Cancel]", "/flang cancel", ChatFormatting.RED));
        say(ask);
    }

    /** Called on the client thread by {@link LinkServer} when `flang watch` connects. */
    static void offerWatch(WatchSession session) {
        if (watch != null || pendingWatch != null) {
            session.stop("another flang watch is already running; stop it with /flang stop");
            return;
        }
        if (Minecraft.getInstance().player == null) {
            session.stop("not in a world");
            return;
        }
        if (trusted) {
            startWatch(session);
            return;
        }
        pendingWatch = session;
        pendingTicks = 0;
        MutableComponent ask = Component.literal("flang watch wants to place " + session.source
                + " on your plot whenever it changes, replacing lines with the same name. ");
        ask.append(button("[Accept]", "/flang accept", ChatFormatting.GREEN));
        ask.append(" ");
        ask.append(button("[Always this session]", "/flang trust", ChatFormatting.AQUA));
        ask.append(" ");
        ask.append(button("[Cancel]", "/flang cancel", ChatFormatting.RED));
        say(ask);
    }

    private static void startWatch(WatchSession session) {
        watch = session;
        session.setStatus("watching for changes", false);
        session.events.add(PlaceJob.event("watching", null, null));
        Minecraft mc = Minecraft.getInstance();
        if (mc.player != null && mc.getConnection() != null && !(DEV.known() && mc.player.isCreative())) {
            mc.getConnection().sendCommand("dev");
        }
    }

    private static void stopWatch() {
        if (watch == null) {
            say(Component.literal("No flang watch is running."));
            return;
        }
        if (active != null && active.watch == watch) {
            active.fail("flang watch was stopped");
            active.cleanup();
            active = null;
        }
        watch.stop("stopped in game");
        watch = null;
        say(Component.literal("Stopped flang watch."));
    }

    /** Called on the client thread by {@link LinkServer} when a watch connection closes. */
    static void watchClosed(WatchSession session) {
        if (pendingWatch == session) pendingWatch = null;
        if (watch != session) return;
        watch = null;
        if (active != null && active.watch == session) active.disconnected = true;
        say(Component.literal("flang watch ended."));
    }

    private static MutableComponent button(String text, String command, ChatFormatting color) {
        return Component.literal(text).withStyle(Style.EMPTY.withColor(color).withUnderlined(true)
                .withClickEvent(new ClickEvent.SuggestCommand(command)));
    }

    private static void accept() {
        if (pendingWatch != null) {
            WatchSession session = pendingWatch;
            pendingWatch = null;
            startWatch(session);
            return;
        }
        if (pending == null) {
            say(Component.literal("Nothing is waiting for approval."));
            return;
        }
        PlaceJob job = pending;
        pending = null;
        start(job);
    }

    private static void start(PlaceJob job) {
        active = job;
        job.begin();
    }

    private static void cancel() {
        if (pendingWatch != null) {
            pendingWatch.stop("cancelled in game");
            pendingWatch = null;
        } else if (pending != null) {
            pending.fail("cancelled in game");
            pending = null;
        } else if (active != null) {
            active.fail("cancelled in game");
            active.cleanup();
            active = null;
        } else {
            say(Component.literal("Nothing to cancel."));
        }
    }

    private static void status() {
        String where = DEV.known()
                ? "code area origin x=" + DEV.originX + " z=" + DEV.originZ + ", floor y=" + DEV.floorY + ", width " + DEV.codeWidth
                : "code area unknown (it is detected when you enter dev mode)";
        String job = active != null ? "placing " + active.source
                : pending != null || pendingWatch != null ? "waiting for /flang accept" : "idle";
        if (watch != null) job += "; watching " + watch.source;
        say(Component.literal(where + "; " + job + (trusted ? "; trusted" : "")));
    }

    private static void tick(Minecraft mc) {
        if (pending != null && ++pendingTicks > 20 * 60) {
            pending.fail("not accepted within a minute");
            say(Component.literal("Placement request expired."));
            pending = null;
        }
        if (pendingWatch != null && ++pendingTicks > 20 * 60) {
            pendingWatch.stop("not accepted within a minute");
            say(Component.literal("flang watch request expired."));
            pendingWatch = null;
        }
        if (active != null) {
            try {
                active.tick(mc);
            } catch (RuntimeException e) {
                LOG.error("placement failed", e);
                active.fail("internal error: " + e);
                active.cleanup();
            }
            if (active.finished()) active = null;
        }
    }

    private static void onSystemMessage(String text) {
        if (text.equals("» You are now in dev mode.")) {
            var player = Minecraft.getInstance().player;
            if (player != null) DEV.enteredDev(player.position());
        }
        if (active != null) active.lastServerMessage = text;
    }

    static void say(Component message) {
        var player = Minecraft.getInstance().player;
        if (player == null) return;
        player.sendSystemMessage(Component.literal("[flang] ").withStyle(ChatFormatting.GOLD).append(message.copy().withStyle(ChatFormatting.WHITE)));
    }
}
