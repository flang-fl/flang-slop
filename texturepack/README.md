# Texture pack

A resource pack for the game. `pack/` holds its files, and `texturepack.zip`, built from them by `build.py`, is what players download.

After changing anything in `pack/`, run `python3 texturepack/build.py`, commit the zip with it, and push. Then send players the zip at that commit:

```
https://raw.githubusercontent.com/flang-fl/flang-slop/<commit>/texturepack/texturepack.zip
```

`<commit>` is the full hash from `git rev-parse HEAD`. Use a commit link, not `master`: DiamondFire downloads packs through its own proxy, which caches each URL. A link that stays the same keeps serving an old pack long after the file changes, and a new commit gives a new URL.

## Glyphs

Glyphs live in their own fonts (`custom:...`), so ordinary text is unchanged. Use them through MiniMessage's font tag:

| Text | Shows |
|------|-------|
| `<font:custom:emoji>🌊</font>` | 🌊 mirrored left to right |
| `<font:custom:outlined><!shadow>🌊</font>` | 🌊 with a black outline |
| `<font:custom:outlined_mirrored><!shadow>🌊</font>` | 🌊 mirrored, with a black outline |

The mirrored wave is Minecraft's own 🌊 glyph flipped: the 8×8 bitmap from `textures/font/nonlatin_european.png` (Minecraft 26.3), which the default font draws in place of Unifont's.

A text shadow always falls down and to the right, so under a mirrored glyph it looks off. Show the wave and its mirror without shadows: `<!shadow>🌊</!shadow> ... <font:custom:emoji><!shadow>🌊</font>`.

The outlined glyphs carry a one-pixel black outline, drawn in place of a shadow; use them with `<!shadow>`. The text color tints only the wave: black stays black.

## Sending it

DiamondFire's Send Resource Pack action (`player_action "ResourcePack"`) takes the URL above:
- it needs a direct link to a `.zip`;
- the pack may be at most 10 MiB, or 40 MiB with the plot addon;
- a player can be sent a pack only once;
- the action needs the plot owner to have the Overlord rank.

`pack.mcmeta` declares formats 69 (Minecraft 1.21.9) through 97 (26.3).
