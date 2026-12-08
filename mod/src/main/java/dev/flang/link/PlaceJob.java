package dev.flang.link;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import net.minecraft.client.Minecraft;
import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.client.player.LocalPlayer;
import net.minecraft.core.BlockPos;
import net.minecraft.core.Direction;
import net.minecraft.core.component.DataComponents;
import net.minecraft.nbt.CompoundTag;
import net.minecraft.network.chat.Component;
import net.minecraft.network.protocol.game.ServerboundPlayerInputPacket;
import net.minecraft.network.protocol.game.ServerboundSetCreativeModeSlotPacket;
import net.minecraft.world.InteractionHand;
import net.minecraft.world.entity.player.Input;
import net.minecraft.world.item.ItemStack;
import net.minecraft.world.item.Items;
import net.minecraft.world.item.component.CustomData;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.phys.BlockHitResult;
import net.minecraft.world.phys.Vec3;

import java.util.ArrayList;
import java.util.HashSet;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.concurrent.LinkedBlockingQueue;

/**
 * One placement request: enter dev mode if needed, plan where each template
 * goes (over the existing line with the same sign text when replacing, or a
 * free line start), then for each template fly within reach, sneak-break the
 * old line, place the template item, and wait until its sign shows up.
 * Finally the player's inventory is restored, which also removes the
 * templates DF hands back for broken lines.
 */
final class PlaceJob {
    static final class Template {
        String label;
        /** First two sign lines of the template's line starter. */
        String sign0;
        String sign1;
        ItemStack item;
        BlockPos pos;
        boolean replacing;
        /** Unchanged since flang last placed it: skip it when its line is already there. */
        boolean skipIfPresent;
        /** A line flang placed whose template is gone: break it and place nothing. */
        boolean remove;
    }

    private enum Phase { ENSURE_DEV, WAIT_DEV, PLAN, MOVE, BREAK, WAIT_BREAK, PLACE, WAIT_PLACE, DONE }

    private static final int REACH_MARGIN = 1;
    private static final double STEP = 8.0;

    final String source;
    final boolean replace;
    final List<Template> templates = new ArrayList<>();
    /** Events back to the flang command; a watch session's queue for its jobs. */
    final LinkedBlockingQueue<JsonObject> events;
    /** The watch session that sent this job, or null for a one-off placement. */
    WatchSession watch;
    volatile boolean disconnected;
    String lastServerMessage = "";

    private Phase phase = Phase.ENSURE_DEV;
    private int index;
    private int timer;
    private int attempts;
    private int placed;
    private int replaced;
    private int unchanged;
    private int removed;
    private boolean finished;
    private ItemStack[] inventoryBefore;

    private PlaceJob(String source, boolean replace, LinkedBlockingQueue<JsonObject> events) {
        this.source = source;
        this.replace = replace;
        this.events = events;
    }

    static PlaceJob fromJson(JsonObject request, LinkedBlockingQueue<JsonObject> events) {
        PlaceJob job = new PlaceJob(
                request.has("source") ? request.get("source").getAsString() : "flang",
                !request.has("replace") || request.get("replace").getAsBoolean(),
                events);
        for (JsonElement element : request.getAsJsonArray("templates")) {
            JsonObject t = element.getAsJsonObject();
            Template template = new Template();
            template.label = t.get("label").getAsString();
            template.sign0 = t.get("sign0").getAsString();
            template.sign1 = t.get("sign1").getAsString();
            template.item = templateItem(t.get("display_name").getAsString(), t.get("template_data").getAsString());
            template.skipIfPresent = t.has("skip_if_present") && t.get("skip_if_present").getAsBoolean();
            job.templates.add(template);
        }
        if (request.has("remove")) {
            for (JsonElement element : request.getAsJsonArray("remove")) {
                JsonObject t = element.getAsJsonObject();
                Template template = new Template();
                template.label = t.get("label").getAsString();
                template.sign0 = t.get("sign0").getAsString();
                template.sign1 = t.get("sign1").getAsString();
                template.remove = true;
                job.templates.add(template);
            }
        }
        if (job.templates.isEmpty()) throw new IllegalArgumentException("no templates");
        return job;
    }

    /** The ender chest item DF reads templates from (same format as `flang build`'s give command). */
    static ItemStack templateItem(String displayName, String templateData) {
        CompoundTag bukkit = new CompoundTag();
        bukkit.putString("hypercube:codetemplatedata", templateData);
        CompoundTag root = new CompoundTag();
        root.put("PublicBukkitValues", bukkit);
        ItemStack stack = new ItemStack(Items.ENDER_CHEST);
        stack.set(DataComponents.CUSTOM_DATA, CustomData.of(root));
        stack.set(DataComponents.CUSTOM_NAME, Component.literal(displayName).withStyle(s -> s.withItalic(false)));
        return stack;
    }

    // ---- events back to the CLI ----------------------------------------------------

    static JsonObject event(String kind, String key, String value) {
        JsonObject o = new JsonObject();
        o.addProperty("event", kind);
        if (key != null) o.addProperty(key, value);
        return o;
    }

    void progress(String message) {
        events.add(event("progress", "message", message));
    }

    void fail(String message) {
        if (finished) return;
        finished = true;
        phase = Phase.DONE;
        events.add(event("error", "message", message));
        FlangLink.say(Component.literal("Placement failed: " + message));
    }

    boolean finished() {
        return finished;
    }

    // ---- state machine -------------------------------------------------------------

    void begin() {
        LocalPlayer player = Minecraft.getInstance().player;
        if (player == null) {
            fail("not in a world");
            return;
        }
        var inv = player.getInventory();
        inventoryBefore = new ItemStack[36];
        for (int i = 0; i < 36; i++) inventoryBefore[i] = inv.getItem(i).copy();
        if (watch == null) FlangLink.say(Component.literal("Placing " + templates.size() + " template(s) from " + source + "…"));
    }

    void tick(Minecraft mc) {
        if (finished) return;
        if (disconnected) {
            fail("the flang command disconnected");
            cleanup();
            return;
        }
        LocalPlayer player = mc.player;
        ClientLevel level = mc.level;
        if (player == null || level == null || mc.gameMode == null || mc.getConnection() == null) {
            fail("not in a world");
            return;
        }
        switch (phase) {
            case ENSURE_DEV -> {
                if (FlangLink.DEV.known() && player.isCreative()) {
                    phase = Phase.PLAN;
                } else {
                    progress("switching to dev mode");
                    mc.getConnection().sendCommand("dev");
                    phase = Phase.WAIT_DEV;
                    timer = 0;
                }
            }
            case WAIT_DEV -> {
                if (FlangLink.DEV.known() && player.isCreative()) {
                    phase = Phase.PLAN;
                    timer = 0;
                } else if (++timer > 200) {
                    fail("could not enter dev mode; run /dev on your plot and try again");
                }
            }
            case PLAN -> {
                if (++timer < 10) return; // let the code area's chunks arrive after /dev
                plan(level);
            }
            case MOVE -> move(player, level);
            case BREAK -> {
                Template t = templates.get(index);
                var conn = mc.getConnection();
                // DF removes a whole line when its first block is broken while sneaking.
                conn.send(new ServerboundPlayerInputPacket(new Input(false, false, false, false, false, true, false)));
                mc.gameMode.startDestroyBlock(t.pos, Direction.UP);
                mc.gameMode.stopDestroyBlock();
                conn.send(new ServerboundPlayerInputPacket(player.getLastSentInput()));
                phase = Phase.WAIT_BREAK;
                timer = 0;
            }
            case WAIT_BREAK -> {
                Template t = templates.get(index);
                if (level.getBlockState(t.pos).isAir() && DevArea.signLines(level, t.pos.west()) == null) {
                    if (t.remove) {
                        removed++;
                        events.add(removedEvent(t, false));
                        next();
                        return;
                    }
                    phase = Phase.PLACE;
                    attempts = 0;
                } else if (++timer > 60) {
                    if (++attempts < 2) {
                        phase = Phase.BREAK;
                    } else {
                        fail("could not remove the " + (t.remove ? "deleted" : "old") + " `" + t.label + "` line at " + t.pos.toShortString() + serverHint());
                        cleanup();
                    }
                }
            }
            case PLACE -> {
                Template t = templates.get(index);
                var inv = player.getInventory();
                int slot = inv.getSelectedSlot();
                inv.setItem(slot, t.item.copy());
                mc.getConnection().send(new ServerboundSetCreativeModeSlotPacket(36 + slot, t.item.copy()));
                // Clicking the (air) target block itself places the item there,
                // because air is replaceable.
                BlockHitResult hit = new BlockHitResult(Vec3.atCenterOf(t.pos), Direction.UP, t.pos, false);
                mc.gameMode.useItemOn(player, InteractionHand.MAIN_HAND, hit);
                phase = Phase.WAIT_PLACE;
                timer = 0;
            }
            case WAIT_PLACE -> {
                Template t = templates.get(index);
                String[] sign = DevArea.signLines(level, t.pos.west());
                if (sign != null && sign[0].equals(t.sign0) && sign[1].equals(t.sign1)) {
                    if (t.replacing) replaced++; else placed++;
                    JsonObject e = event("placed", "label", t.label);
                    e.addProperty("replaced", t.replacing);
                    e.addProperty("x", t.pos.getX());
                    e.addProperty("y", t.pos.getY());
                    e.addProperty("z", t.pos.getZ());
                    events.add(e);
                    next();
                } else if (++timer > 80) {
                    var state = level.getBlockState(t.pos);
                    if (++attempts < 2 && (state.isAir() || state.is(Blocks.ENDER_CHEST))) {
                        phase = Phase.PLACE;
                    } else {
                        fail("`" + t.label + "` did not appear at " + t.pos.toShortString() + serverHint());
                        cleanup();
                    }
                }
            }
            case DONE -> {}
        }
    }

    private String serverHint() {
        return lastServerMessage.isEmpty() ? "" : " (last server message: \"" + lastServerMessage + "\")";
    }

    private void plan(ClientLevel level) {
        DevArea dev = FlangLink.DEV;
        var player = Minecraft.getInstance().player;
        boolean found = player != null && dev.locate(level, player.blockPosition());
        if (!found && dev.known()) found = dev.locate(level, new BlockPos(dev.originX - 10, 49, dev.originZ + 10));
        if (!found) {
            progress("could not find the code area's border; using the dev spawn");
        }
        boolean anySkips = templates.stream().anyMatch(t -> t.skipIfPresent || t.remove);
        Map<String, BlockPos> existing = replace || anySkips ? dev.scanLines(level) : Map.of();
        Set<BlockPos> taken = new HashSet<>();
        // Deleted lines: break the ones still there.
        templates.removeIf(t -> {
            if (!t.remove) return false;
            BlockPos old = existing.get(DevArea.key(t.sign0, t.sign1));
            if (old == null || !taken.add(old)) {
                events.add(removedEvent(t, true));
                return true;
            }
            t.pos = old;
            return false;
        });
        // Unchanged templates whose line is there need nothing.
        templates.removeIf(t -> {
            if (!t.skipIfPresent) return false;
            BlockPos old = existing.get(DevArea.key(t.sign0, t.sign1));
            if (old == null) return false;
            taken.add(old);
            unchanged++;
            return true;
        });
        for (Template t : templates) {
            if (!replace || t.remove) continue;
            BlockPos old = existing.get(DevArea.key(t.sign0, t.sign1));
            if (old != null && taken.add(old)) {
                t.pos = old;
                t.replacing = true;
            }
        }
        for (Template t : templates) {
            if (t.pos != null) continue;
            BlockPos free = dev.freeLineStart(level, taken);
            if (free == null) {
                fail("no free line start left in the code area for `" + t.label + "`");
                return;
            }
            t.pos = free;
            taken.add(free);
        }
        long replacing = templates.stream().filter(t -> t.replacing).count();
        long removing = templates.stream().filter(t -> t.remove).count();
        progress("replacing " + replacing + " line(s), placing " + (templates.size() - replacing - removing) + " new"
                + (removing > 0 ? ", removing " + removing : "")
                + (unchanged > 0 ? ", " + unchanged + " unchanged" : ""));
        index = 0;
        if (templates.isEmpty()) {
            finish();
            return;
        }
        startTemplate();
    }

    private JsonObject removedEvent(Template t, boolean missing) {
        JsonObject e = event("removed", "label", t.label);
        e.addProperty("missing", missing);
        if (t.pos != null) {
            e.addProperty("x", t.pos.getX());
            e.addProperty("y", t.pos.getY());
            e.addProperty("z", t.pos.getZ());
        }
        return e;
    }

    private void startTemplate() {
        phase = Phase.MOVE;
        timer = 0;
        attempts = 0;
    }

    private void next() {
        index++;
        if (index < templates.size()) {
            startTemplate();
            return;
        }
        finish();
    }

    private void finish() {
        cleanup();
        finished = true;
        phase = Phase.DONE;
        JsonObject done = event("done", null, null);
        done.addProperty("placed", placed);
        done.addProperty("replaced", replaced);
        done.addProperty("unchanged", unchanged);
        done.addProperty("removed", removed);
        events.add(done);
        if (watch == null) {
            FlangLink.say(Component.literal("Placed " + placed + " and replaced " + replaced + " line(s) from " + source
                    + (removed > 0 ? "; removed " + removed : "")
                    + (unchanged > 0 ? "; " + unchanged + " unchanged." : ".")));
        }
    }

    /** Fly within reach of the current template's position, at most {@value #STEP} blocks per tick. */
    private void move(LocalPlayer player, ClientLevel level) {
        Template t = templates.get(index);
        // Stand in the lane two blocks west of the line (its sign is one block west).
        Vec3 target = new Vec3(t.pos.getX() - 2 + 0.5, t.pos.getY(), t.pos.getZ() + 0.5);
        double reach = player.blockInteractionRange() - REACH_MARGIN;
        player.getAbilities().flying = true;
        player.setDeltaMovement(Vec3.ZERO);
        if (player.getEyePosition().distanceTo(Vec3.atCenterOf(t.pos)) <= reach) {
            phase = t.replacing || t.remove ? Phase.BREAK : Phase.PLACE;
            return;
        }
        if (++timer > 400) {
            fail("could not get within reach of " + t.pos.toShortString());
            cleanup();
            return;
        }
        Vec3 from = player.position();
        Vec3 delta = target.subtract(from);
        double length = delta.length();
        for (double step : new double[]{STEP, 4, 2, 1}) {
            Vec3 base = length <= step ? target : from.add(delta.normalize().scale(step));
            for (double dy : new double[]{0, 1, 2, 3, -1, -2}) {
                Vec3 candidate = base.add(0, dy, 0);
                if (level.noCollision(player, player.getBoundingBox().move(candidate.subtract(from)))) {
                    player.setPos(candidate);
                    return;
                }
            }
        }
        fail("the way to " + t.pos.toShortString() + " is blocked");
        cleanup();
    }

    /** Put the inventory back as it was, removing templates DF gave back for replaced lines. */
    void cleanup() {
        Minecraft mc = Minecraft.getInstance();
        LocalPlayer player = mc.player;
        if (player == null || mc.getConnection() == null || inventoryBefore == null) return;
        var inv = player.getInventory();
        for (int i = 0; i < 36; i++) {
            ItemStack before = inventoryBefore[i];
            if (ItemStack.matches(inv.getItem(i), before)) continue;
            inv.setItem(i, before.copy());
            // Creative-inventory slot numbers: hotbar 36..44, main inventory 9..35.
            int menuSlot = i < 9 ? 36 + i : i;
            mc.getConnection().send(new ServerboundSetCreativeModeSlotPacket(menuSlot, before.copy()));
        }
        inventoryBefore = null;
    }
}
