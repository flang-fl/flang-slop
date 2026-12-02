# Question

What happens when a function or event handler compiles to a DiamondFire code line too long for the plot's code area?

Code lines are laid out in a row in the plot's code area, which is only so long. A handler with inlined helpers or `@for` unrolling can easily pass that length, as Starforge's shop and menu functions did. Splitting by hand works, but the split exists only because of a size limit, so it obscures the code.

How long a line is in Minecraft blocks follows Hypercube's `lengthInBlocks`:
- a code block is 2 blocks long (the block and its connector), unless it carries pistons, then 1. Blocks with pistons are the conditions (`if player`, `if variable`, `if game`, `if entity`), `repeat` and `else`;
- an opening bracket is 1 block and a closing bracket is 2 (air and a piston).

So `if x { a; b }` is 1 + 1 + 2 + 2 + 2 = 8 blocks long.

Moving part of a line into another function changes nothing about how it runs:
- **Variables:** DiamondFire stores a variable passed to a function as a reference to the caller's variable. Reads and writes inside the function reach the caller's variable, and a reference to a reference resolves to the original. Flang's `mut` parameters already rely on this ([Question 098](098_Changing_a_value_through_a_call.md)).
- **Thread:** a `Call Function` continues the same thread, so the selection, the event's targets and `End` behave the same.
- **What can't move:** a `Return` would return from the new function instead of the original, and a loop's `Stop Repeat` or `Skip Iteration` needs its loop in the same function.

# Research

- [Hypercube `ActionBlockCode.lengthInBlocks`](https://github.com/MCDiamondFire/diamondfire/blob/77e179842de54a8f72f4a2996ff038927cb7d2c0/hypercube.core/src/main/java/com/mcdiamondfire/code/compiler/blockcode/ActionBlockCode.java) and [`BracketBlockCode.lengthInBlocks`](https://github.com/MCDiamondFire/diamondfire/blob/77e179842de54a8f72f4a2996ff038927cb7d2c0/hypercube.core/src/main/java/com/mcdiamondfire/code/compiler/blockcode/BracketBlockCode.java) — the length rules above. A template item's lore shows the same count ("Length: N Blocks", `CodeTemplates.toItem`).
- [Hypercube `LineVariableContainer.addFromSet`](https://github.com/MCDiamondFire/diamondfire/blob/77e179842de54a8f72f4a2996ff038927cb7d2c0/hypercube.core/src/main/java/com/mcdiamondfire/code/executor/variable/line/LineVariableContainer.java) and [`LineReferenceVariable`](https://github.com/MCDiamondFire/diamondfire/blob/77e179842de54a8f72f4a2996ff038927cb7d2c0/hypercube.core/src/main/java/com/mcdiamondfire/code/executor/variable/line/LineReferenceVariable.java) — a variable argument becomes a reference in the called function; writes go to the caller's variable even when it was never set.
- [Hypercube `WarpInstruction`](https://github.com/MCDiamondFire/diamondfire/blob/77e179842de54a8f72f4a2996ff038927cb7d2c0/hypercube.core/src/main/java/com/mcdiamondfire/code/executor/reader/instruction/type/WarpInstruction.java) — a function call jumps within the same `EventThread`, which holds the selection.
- [Zhao and Amaral, *Function Outlining and Partial Inlining* (SBAC-PAD 2005)](https://doi.org/10.1109/CAHPC.2005.26) — function outlining, the reverse of inlining: moving a region of code into a new function, with the values it shares passed in and out.
- [Question 069](069_DiamondFire_low_level_IR.md) — the DF IR the splitting works on; [Question 098](098_Changing_a_value_through_a_call.md) — variable parameters.

# Answers

## A. The compiler splits long lines automatically

After optimizing, every line longer than the limit has runs of its blocks moved into new functions (`draw_main~1`, `draw_main~2`, ...), each replaced by a `Call Function`.
- Variables the run shares with the rest of the line are passed as variable parameters, so they are shared by reference.
- A run that returns from the function, or leaves a loop outside itself, stays.
- A conditional or loop too long for one function is split from inside.

The source stays as written. The cost is a function call and a few extra code lines per split.

## B. A warning; the programmer splits

The compiler reports lines past the limit, and the programmer moves code into functions. Nothing is hidden, but code gets shaped by a size limit.

## C. An error

Like B, but the build fails. This guarantees the templates fit, at the cost of splitting by hand every time.

# Selected answer

**A**, with a limit of 300 Minecraft blocks. The user asked on 2026-12-02 for "line splitting so that the output templates never exceed 300 minecraft blocks of length".
