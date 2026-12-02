# Question

Can DiamondFire-targeted flang code treat shared plot variables as atomic, and how should that target-specific state interact with future borrowing rules?

The click-counter prototype uses a named DiamondFire `GAME` variable through provisional `df_game_*` calls. This is target storage, not yet a language-level `global` binding. The user's proposal is that DF's execution model may make globals simple if actions execute atomically and there are no parallel threads. The exact guarantee remains open.

# Research

- [DiamondFire `EventExecutor`](https://github.com/MCDiamondFire/diamondfire/blob/159203552e55911f220d7a838add0542b3a89554/hypercube.core/src/main/java/com/mcdiamondfire/code/executor/reader/EventExecutor.java) executes an event through its instruction reader; this suggests a sequential code path for an active event, but does not itself establish a language-wide atomicity guarantee.
- [DiamondFire `WaitInstruction`](https://github.com/MCDiamondFire/diamondfire/blob/159203552e55911f220d7a838add0542b3a89554/hypercube.core/src/main/java/com/mcdiamondfire/code/executor/reader/instruction/type/WaitInstruction.java) schedules continuation of an event for later. Other events can run while an event is suspended, so a multi-action read/modify/write sequence must not automatically be treated as indivisible.
- [DiamondFire `IncrementVariableAction`](https://github.com/MCDiamondFire/diamondfire/blob/159203552e55911f220d7a838add0542b3a89554/hypercube.core/src/main/java/com/mcdiamondfire/code/codeblocks/variable/variableset/numerical/IncrementVariableAction.java) performs an increment within one DF action. This motivates using a single action for the prototype counter, while the exact atomicity contract still needs verification.
- [DiamondFire `VariableScope`](https://github.com/MCDiamondFire/diamondfire/blob/159203552e55911f220d7a838add0542b3a89554/hypercube.core/src/main/java/com/mcdiamondfire/code/executor/variable/scope/VariableScope.java) distinguishes `GAME` (`unsaved`), `LOCAL`, `SAVE`, and `LINE` scopes.
- [Question 058](058_Concurrency_model.md) covers flang's general concurrency model; a DF-specific rule must not silently decide PC concurrency semantics.
- [Question 054](054_Memory_and_aliasing.md) covers ownership and borrowing, which a first-class shared binding would need to address.

# Answers

## A. Target-specific sequential actions with explicit suspension boundaries

DF game variables may be shared between event handlers. A single DF action, such as `+=`, is treated as one indivisible operation. Separate actions may interleave with other events at waits or other suspension points. General flang borrowing rules remain independent; access to DF game variables goes through a target-specific API until those rules are designed.

```flang
let clicks = df_game_increment_num("clicks");
```

## B. First-class shared bindings with borrowing rules

Expose plot-wide state as flang bindings and define how event handlers borrow or mutate it. This is more convenient at call sites but requires a rule for aliasing, suspension, and multiple active events before the syntax is sound.

```flang
global clicks: DfNum = df_num(0); // illustrative only
```

## C. No shared bindings; only explicit DF storage operations

Keep game variables behind named operations. The API states which operations are single DF actions, and ordinary flang variables never imply shared storage. This avoids a general global-borrowing rule but makes state access more verbose.

# Selected answer

**A, combined with C's explicit storage operations.** DiamondFire plot state is reached through typed storage handles from the DF standard library, declared as file-level compile-time bindings rather than first-class `global` bindings. Each handle operation is an explicit function; operations documented as single DF actions, such as `add` lowering to one `+=`, are indivisible, while separate operations may interleave with other events at waits or other suspension points. General borrowing rules do not yet apply to this storage. The handle names, constructors, scopes, and per-player keying are provisional:

```flang
comp df = @import("df");
comp round = df.Game(DfNum) { name = "round" };
comp coins = df.PerPlayer(DfNum) { name = "coins", saved = true };

fn on_click(e: df.RightClick) {
    coins.add(e.player(), 5);   // one `+=` action
    let r = round.get();
}
```
