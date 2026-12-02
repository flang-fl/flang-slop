# flang link

A client-side Fabric mod (Minecraft 26.3) that places flang's DiamondFire
templates on your plot:

```bash
cargo run -p flang -- build plot-tests/selftest.fl --place
```

## Install

```bash
cd mod && ./gradlew build        # → build/libs/flang-link-0.1.0.jar
```

Copy the jar into your Fabric 26.3 profile's `mods/` folder next to Fabric
API. It works alongside CodeClient.

## How it works

1. `flang build --place` (or `flang place FILE.df.json`) connects to the mod on
   `127.0.0.1:31376` and sends the templates.
2. The mod asks in chat: **[Accept]**, **[Always this session]** or **[Cancel]**.
   Clicking one fills in the command (`/flang accept`, `/flang trust`, or
   `/flang cancel`), and pressing Enter runs it. Nothing is placed until you
   accept.
3. If you are not in dev mode, the mod runs `/dev`. It then finds the code
   area from the stone border DF draws around it at y = 49: the corner is the
   stone block with border to its east and south only, and the border's first
   row gives the area's width. If no border is found near you, it falls back
   to where dev mode put you. DF doesn't always put you on the dev spawn; it
   didn't after a plot clear.
4. For each template, it looks for an existing line whose sign matches (same
   event or function name). It sneak-breaks that line and places the new
   template in its spot. Templates without an existing line go to the next
   free line start.
5. It flies you within reach of each spot, places the template item, and waits
   until the line's sign appears. Each result is reported back to the
   terminal.
6. Afterwards your inventory is restored. This removes the templates DF hands
   back for the lines it replaced.

`flang place --no-replace FILE.df.json` keeps existing lines and places new
copies beside them.

## Commands

| Command | |
|---|---|
| `/flang accept` / `/flang cancel` | answer a pending request, or cancel a running one |
| `/flang trust` / `/flang untrust` | accept requests without asking until the game restarts |
| `/flang status` | the detected code area and current job |
| `/flang width <blocks>` | set the code area width (20 by default; 300 on Mega plots) |

## Not yet verified in game

- Finding the code area from its border (from Hypercube's
  `PlotUtil.drawDevBorder`). The dev-spawn offsets it replaces worked until a
  plot clear moved where `/dev` puts you.
- That a sneaking input packet sent right before breaking makes DF remove the
  whole line. CodeClient's source notes the same step as untested.
- Flying in steps of 8 blocks per tick without the server rubber-banding you.

The mod stops with an error naming the line and DF's last chat message if
something does not happen within a few seconds.
