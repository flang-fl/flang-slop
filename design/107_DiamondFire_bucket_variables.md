# Question

How does flang's DiamondFire standard library use bucket variables, so that a player's data (one profile at a time) lives in a bucket keyed like `<uuid>-<profile>` in a namespace you created?

Today per-player data is in saved variables (`df.PerPlayer`, [Question 071](071_DiamondFire_global_state_and_atomicity.md)), and those don't scale:
- **Always loaded:** every saved variable of every player who ever joined stays loaded.
- **Size budget:** the plot's saved variables share 10 MB (uncompressed). Past it the whole save fails, and developers only get a warning.
- **Count cap:** at most 500,000 variables can be loaded; past that, new ones are silently not stored.

Bucket variables fix this. A bucket is a named group of variables in a namespace (yours, set up with an alias on the plot). It is loaded and saved on demand, so only online players' data takes memory.

**Hypercube's behaviour** (from the source):
- **What a variable names:** a bucket variable names its variable, its bucket key and its namespace alias. In templates it is a `bucket_var` item: `{ name, key, namespace_type: ALIAS | DEFAULT, namespace_alias }`.
- **The key is computed when the code runs.** It is a text expression, so `%var(...)` in it works, and `<uuid>-<profile>` can be built at runtime.
- **Loading** (Set Variable → Load Bucket) pauses the code until the bucket is in, then sets a result variable:
  - `"success"`, or
  - an error: `active_lock` (loaded on another plot), `unknown_namespace`, `no_access`, `loaded_buckets_limit_reached`, `namespace_bucket_limit_reached`, `bucket_key_too_long`, `throttled`, `internal`.
- **Saving:** Save Bucket, and Save & Unload Bucket. The plot saves and unloads all its buckets when it shuts down.
- **Unloaded buckets do nothing.** Reading or writing a variable of a bucket that isn't loaded goes to a do-nothing container: reads give 0, and writes are silently lost.
- **Limits:**
  - 64 KB per bucket;
  - 100,000 buckets and 100 MB per namespace;
  - 25 + 2 × players buckets loaded at once on a plot.

# Research

- [Hypercube `BucketVariableSerializer`](https://github.com/MCDiamondFire/diamondfire/blob/77e179842de54a8f72f4a2996ff038927cb7d2c0/hypercube.core/src/main/java/com/mcdiamondfire/code/compiler/item/serialization/CodeItemSerializers.java) — the `bucket_var` template format.
- [Hypercube `VariableBucketKey`](https://github.com/MCDiamondFire/diamondfire/blob/77e179842de54a8f72f4a2996ff038927cb7d2c0/hypercube.core/src/main/java/com/mcdiamondfire/code/executor/variable/bucket/VariableBucketKey.java) — the key is parsed as a text expression at runtime.
- [Hypercube `BucketVariableValue`](https://github.com/MCDiamondFire/diamondfire/blob/77e179842de54a8f72f4a2996ff038927cb7d2c0/hypercube.core/src/main/java/com/mcdiamondfire/code/executor/variable/bucket/BucketVariableValue.java) — falls back to a do-nothing container when the bucket isn't loaded.
- [Hypercube `LoadBucketAction`](https://github.com/MCDiamondFire/diamondfire/blob/77e179842de54a8f72f4a2996ff038927cb7d2c0/hypercube.core/src/main/java/com/mcdiamondfire/code/codeblocks/variable/variableset/setting/LoadBucketAction.java) and [`BucketLoadResult`](https://github.com/MCDiamondFire/diamondfire/blob/77e179842de54a8f72f4a2996ff038927cb7d2c0/hypercube.core/src/main/java/com/mcdiamondfire/code/executor/variable/bucket/result/BucketLoadResult.java) — loading suspends the code and reports success or a cause.
- [Hypercube `BucketLimits`](https://github.com/MCDiamondFire/diamondfire/blob/77e179842de54a8f72f4a2996ff038927cb7d2c0/hypercube.core/src/main/java/com/mcdiamondfire/code/executor/variable/bucket/BucketLimits.java) and [`Plot`](https://github.com/MCDiamondFire/diamondfire/blob/77e179842de54a8f72f4a2996ff038927cb7d2c0/hypercube.core/src/main/java/com/mcdiamondfire/plot/Plot.java) (`NORMAL_VARIABLES_LOADED_LIMIT`, `getUncompressedSaveVarLimit`) — the limits above.
- [DiamondFire docs: bucket variables](https://mcdiamondfire.com/docs/bucket-variables/overview/) (linked from `BucketLimits.HELP_LINK`).
- [Question 071](071_DiamondFire_global_state_and_atomicity.md) (typed storage handles), [Question 100](100_Changing_stored_values_in_place.md) (handles as places: `coins[p] += 5`).

# Answers

The examples use the diving game's profiles. Names are illustrative.

## A. A bucket handle with explicit keys

`df.Bucket` names a namespace. Code loads and saves buckets by key, and reads and writes variables in a bucket by key.

```flang
comp data = df.Bucket { namespace = "divegame" };

fn on_join(e: df.events.Join) {
    let p = e.player();
    let key = "{p.uuid}-{ActiveSlot.get(p)}";
    match data.load(key) {
        .Ok => {}
        .Err(why) => { p.kick("could not load your save: {why}"); return; }
    }
    data.var(DfNum, key, "max_oxygen") += 5;
}
fn on_leave(e: df.events.Leave) { data.save_unload("{e.player().uuid}-{ActiveSlot.get(e.player())}"); }
```

- **For:** this is DF's model, and it fits any keying (per player, per profile, per guild, ...).
- **Against:** every use repeats the key and a variable name as text, so a typo is a silent separate variable.

## B. A typed record stored in buckets

A struct type is the bucket's contents, and each field is one variable in the bucket. A handle gives the record for a key as a place.

```flang
comp Profile = struct { created: bool, max_oxygen: DfNum, money: df.Big };
comp profiles = df.BucketStore(Profile) { namespace = "divegame" };

match profiles.load(key) { .Ok => {}, .Err(why) => { ... } }
profiles[key].max_oxygen += 5;
profiles[key].money = profiles[key].money + df.big(10);
profiles.save_unload(key);
```

- **For:** field names and types are checked; the key is still yours to build.
- **Against:** the key is still repeated at each use.

## C. B, plus a per-player handle that builds the key

On top of B, `df.PlayerBucket(Profile)` builds the key from the player and an optional per-player slot (`"<uuid>-<slot>"`). Game code then writes `prof[p].max_oxygen`, as with `df.PerPlayer`.

```flang
comp ActiveSlot = df.PerPlayer(DfNum) { name = "active_slot", saved = true };
comp prof = df.PlayerBucket(Profile) { namespace = "divegame", slot = ActiveSlot };

fn on_join(e: df.events.Join) {
    match prof.load(e.player()) { .Ok => {}, .Err(why) => { ... } }   // key "<uuid>-<slot>"
}
fn on_leave(e: df.events.Leave) { prof.save_unload(e.player()); }

prof[p].max_oxygen += 5;          // anywhere, once loaded
```

- **Switching profile:** save and unload, change `ActiveSlot`, then load. That could be one method, `prof.switch(p, 2)`.
- **For:** game code reads like `PerPlayer`, and everything checked in B stays checked.
- **Against:** one more std type, and the slot convention (`-`, a per-player number) is the std's choice.

In every option, a variable of an unloaded bucket reads 0 and drops writes, as DF does. The std can't cheaply guard this, so the documentation says to load on join before use.

# Selected answer

**C.** Typed records in buckets (`df.BucketStore(T)`, from B), plus `df.PlayerBucket(T)`, a per-player handle that builds the key `"<uuid>-<slot>"` from the player and an optional per-player slot. Game code writes `prof[p].field` as with `df.PerPlayer`. Chosen 2026-12-02.
