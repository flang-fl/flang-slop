package dev.flang.link;

import net.minecraft.client.multiplayer.ClientLevel;
import net.minecraft.core.BlockPos;
import net.minecraft.world.level.block.entity.SignBlockEntity;
import net.minecraft.world.level.block.entity.SignText;
import net.minecraft.world.level.block.entity.SignTextSlot;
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
