package dev.flang.link;

import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.core.BlockPos;
import net.minecraft.world.level.block.entity.SignBlockEntity;
import net.minecraft.world.level.block.entity.SignText;
import net.minecraft.world.level.block.entity.SignTextSlot;
import net.minecraft.world.level.block.Blocks;
import net.minecraft.world.phys.Vec3;

import java.util.HashMap;
import java.util.Map;
import java.util.Set;

/**
 * Geometry of the plot's code area, following Hypercube's GridCodeWorld:
 * the code area spans x in [originX - width, originX - 1] and z from originZ
 * along +z, with code layers every 5 blocks from {@link #floorY}. A line's
 * first block sits at (x, y, z) with its sign at x - 1; lines are 3 blocks
 * apart in x.
 */
final class DevArea {
    Integer originX;
    Integer originZ;
    int floorY = 50;
    /** Code area width; 20 on every plot size except Mega. */
    int codeWidth = 20;
    /** How far along +z to look for existing lines. */
    static final int MAX_LENGTH = 300;

    boolean known() {
        return originX != null && originZ != null;
    }

    void reset() {
        originX = null;
        originZ = null;
    }

    /**
     * Called with the player's position right after DF teleports them into
     * dev mode. The offsets match CodeClient's measurements of the dev spawn.
     */
    void enteredDev(Vec3 spawn) {
        originX = (int) (spawn.x + 11.5);
        originZ = (int) (spawn.z - 10.5);
        floorY = spawn.y < 30 ? 5 : 50;
        FlangLink.LOG.info("code area: origin x={} z={}, floor y={}", originX, originZ, floorY);
    }

    /**
     * Find the code area from its border, which Hypercube draws in stone at
     * y = 49 (PlotUtil.drawDevBorder): a row along the area's first z, from
     * its west edge across its width, and a column along its west edge. Its
     * corner is the stone block with stone east and south of it but not
     * west or north. The row's length is the area's width.
     *
     * The dev spawn alone is not reliable: DF does not always put the player
     * on it (seen after a plot clear, 2026-12-02).
     *
     * @return whether the border was found near {@code around}
     */
    boolean locate(ClientLevel level, BlockPos around) {
        final int y = 49;
        BlockPos best = null;
        for (int dz = -64; dz <= 64; dz++) {
            for (int dx = -48; dx <= 48; dx++) {
                BlockPos p = new BlockPos(around.getX() + dx, y, around.getZ() + dz);
                if (!level.hasChunkAt(p) || !isBorder(level, p)) continue;
                if (isBorder(level, p.west()) || isBorder(level, p.north())) continue;
                if (run(level, p, 1, 0) < 10 || run(level, p, 0, 1) < 10) continue;
                if (best == null || p.distSqr(around) < best.distSqr(around)) best = p;
            }
        }
        if (best == null) return false;
        int width = run(level, best, 1, 0);
        codeWidth = width;
        originX = best.getX() + width;
        originZ = best.getZ();
        FlangLink.LOG.info("code area from its border: origin x={} z={}, width {}", originX, originZ, width);
        return true;
    }

    private static boolean isBorder(ClientLevel level, BlockPos p) {
        var state = level.getBlockState(p);
        return state.is(Blocks.STONE) || state.is(Blocks.NETHERITE_BLOCK);
    }

    /** How many border blocks in a row from {@code start} (included) along (dx, dz). */
    private static int run(ClientLevel level, BlockPos start, int dx, int dz) {
        int n = 0;
        BlockPos p = start;
        while (n < 400 && level.hasChunkAt(p) && isBorder(level, p)) {
            n++;
            p = p.offset(dx, 0, dz);
        }
        return n;
    }

    /** Text of a sign's first two front lines, or null. */
    static String[] signLines(ClientLevel level, BlockPos pos) {
        if (!(level.getBlockEntity(pos) instanceof SignBlockEntity sign)) return null;
        SignText text = sign.getText(SignTextSlot.FRONT);
        var lines = text.getMessages(false);
        return new String[]{lines.get(0).getString(), lines.get(1).getString()};
    }

    /** First blocks of existing lines, keyed by {@link #key} of their sign. */
    Map<String, BlockPos> scanLines(ClientLevel level) {
        Map<String, BlockPos> lines = new HashMap<>();
        for (int y = floorY; y < 255; y += 5) {
            for (int x = originX - codeWidth - 1; x <= originX; x++) {
                for (int z = originZ; z < originZ + MAX_LENGTH; z++) {
                    BlockPos signPos = new BlockPos(x, y, z);
                    if (!level.hasChunkAt(signPos)) break;
                    String[] text = signLines(level, signPos);
                    if (text != null) lines.putIfAbsent(key(text[0], text[1]), signPos.east());
                }
            }
        }
        return lines;
    }

    static String key(String sign0, String sign1) {
        return sign0 + "\u0000" + sign1;
    }

    /** The next free line start at z = originZ, not in {@code taken}. */
    BlockPos freeLineStart(ClientLevel level, Set<BlockPos> taken) {
        for (int y = floorY; y < 255; y += 5) {
            for (int x = originX - 2; originX - x <= codeWidth - 2; x -= 3) {
                BlockPos pos = new BlockPos(x, y, originZ);
                if (taken.contains(pos) || !level.hasChunkAt(pos)) continue;
                if (level.getBlockState(pos).isAir() && level.getBlockState(pos.east()).isAir()
                        && level.getBlockState(pos.west()).isAir()) {
                    return pos;
                }
            }
        }
        return null;
    }
}
