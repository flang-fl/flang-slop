# Texture pack

A resource pack for the game. `pack/` holds its files, and `texturepack.zip`, built from them by `build.py`, is what players download:

```
https://raw.githubusercontent.com/flang-fl/flang-slop/master/texturepack/texturepack.zip
```

After changing anything in `pack/`, run `python3 texturepack/build.py` and commit the zip with it.

## Glyphs

Glyphs live in the font `custom:emoji`, so ordinary text is unchanged. Use them through MiniMessage's font tag:

| Text | Shows |
|------|-------|
| `<font:custom:emoji><!shadow>🌊</font>` | 🌊 mirrored left to right |

The mirrored wave is Minecraft's own 🌊 glyph flipped: the 8×8 bitmap from `textures/font/nonlatin_european.png` (Minecraft 26.3), which the default font draws in place of Unifont's.

A text shadow always falls down and to the right, which looks wrong under a mirrored glyph. So the glyph carries its own shadow, down and to the left, in a grey that the text color tints to a quarter of itself, as Minecraft's shadow is. Turn the real shadow off with `<!shadow>`, or both show.

## Sending it

DiamondFire's Send Resource Pack action (`player_action "ResourcePack"`) takes the URL above:
- it needs a direct link to a `.zip`;
- the pack may be at most 10 MiB, or 40 MiB with the plot addon;
- a player can be sent a pack only once;
- the action needs the plot owner to have the Overlord rank.

`pack.mcmeta` declares formats 69 (Minecraft 1.21.9) through 97 (26.3).
