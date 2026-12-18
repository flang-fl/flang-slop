# Flang Slop
This repository is my attempt at using AI to guide my design work on (and potentially implementation of, although still very tentative on that)
flang from scratch. The idea is that I build a catalogue of questions with answers to build out my language design before
I implemented anything.
## DiamondFire MVP compiler

`flang` compiles a root file to DiamondFire code templates. The root file's compile-time `build` entry registers event handlers. Each handler's event parameter type, such as `df.events.Join`, selects its DiamondFire event:

```flang
comp df = @import("df");

fn on_join(e: df.events.Join) {
    let p = e.player();
    p.send("<green>Welcome, {p.name()}!");
}

comp build = comp fn(ctx: BuildContext) {
    match ctx {
        .DiamondFire(plot) => plot.handle(on_join),
        _ => {}
    }
}
```

```bash
cargo run -p flang -- build examples/coin_rush.fl --print   # writes examples/coin_rush.df.json
cargo run -p flang -- build examples/coin_rush.fl --send    # also gives the templates through CodeClient
cargo run -p flang -- build examples/coin_rush.fl --place   # places them on your plot with the flang-link mod (mod/)
```

The standard library is written in flang. Everyday names are flat in `df` (`df.Player`, `df.Big`, lists, storage handles); large families are namespaces inside it ([Question 106](design/106_DiamondFire_std_sub_files.md)), which programs alias as needed:
- **`df.events`:** the event types, generated from the action dump by `scripts/gen_df_events.py`, plus [`df_event_types.fl`](crates/flang/std/df_event_types.fl).
- **`df.entities`:** entity types ([`df_entities.fl`](crates/flang/std/df_entities.fl)), described below.

`scripts/gen_df_std.sh` assembles `std/df.fl` from [`df_core.fl`](crates/flang/std/df_core.fl), `df_float.fl` and the namespace files. Everything in it is provisional; see `design/001_Design.md` and questions 077–081.

### Traits and operators

A type gets operators by implementing the standard library's operator traits (questions 084, 088–097). The syntax below is provisional:

```flang
comp V2 = struct {
    x: DfNum,
    y: DfNum,
    impl df.Add { fn add(self: Self, o: Self) -> Self { V2 { x = self.x + o.x, y = self.y + o.y } } }
    // The right operand's type is a trait argument: `v * 2`.
    impl df.Mul(DfNum) { inline fn mul(self: Self, k: DfNum) -> Self { V2 { x = self.x * k, y = self.y * k } } }
    // `==` and `!=` (`ne` has a default).
    impl df.Equality { inline fn eq(self: Self, o: Self) -> bool { self.x == o.x && self.y == o.y } }
};
// A left operand of another type (`2 * v`). `Out`, the result type, is an
// associated type; it defaults to `Self`.
impl df.Mul(V2) for DfNum { comp Out = V2; inline fn mul(self: DfNum, v: V2) -> V2 { v * self } }
```

- **Comparisons:** `df.Order` requires `compare(self, other) -> df.Option(df.Ordering)` (`.None` when unordered, as for NaN) and provides `<`, `<=`, `>`, `>=` as defaults that an `impl` may override with faster tests. `df.TotalOrder` (`total_compare -> df.Ordering`) requires `df.TotalEquality` and `df.Order`.
- **Declaring traits:** traits are values: `comp Scale = trait(Rhs: type = Self): OtherTrait { comp Out: type = Self; fn scale(self: Self, by: Rhs) -> Out; };`. A member written with a body is a default that an `impl` may replace; every member without one needs a witness in the `impl` block.
- **Where impls live:** `impl Trait for Type` must be in the file of the trait, of the type, or of a type among the trait's arguments.
- **Calling trait members:** they can be called as methods (`v.add(w)`) when the name is unambiguous; otherwise name the trait: `v.(df.Mul(DfNum)).mul(2)`.
- **Compound assignment:** `a += b` is `a = a + b`.
- **`impl Trait` parameters:** `fn describe(p: df.Player, s: impl Shape) { ... }` accepts any type implementing `Shape`; the function is compiled once per argument type, and each copy is named after it: `describe(Circle)`, `describe(Rect)`. Functions with `comp` parameters are named the same way, `pad(5)` (Question 125). Inside, `s` offers only the members of `Shape` and the traits it requires, operators included: no fields, no inherent methods, and it is not its concrete type. Several traits are written `impl A + B`, and two `impl Trait` parameters are different types (Question 113). `-> impl Trait` results and `dyn Trait` (Questions 114–124) are decided but not implemented yet.
- **Std types:** `df.Big`, `df.F64` and `df.F32` implement the arithmetic and comparison traits (the floats only the partial ones). `df.Big` also takes a `DfNum` on either side (`coins * 2`, `2 * coins`, `coins >= 1000`).
- **Optional values:** `df.Option(T)` is `union { None, Some: T }`. Inside a function that returns an `Option`, `x?` gives the `Some` payload of `x`, or returns `.None` at once (Question 097).
- **Runtime unions:** union values can be decided at runtime and matched with `match`. A union whose alternatives carry nothing (or only such unions, like `df.Option(df.Ordering)`) is one DiamondFire number; others are a tag plus payload variables.

### Lists, dictionaries and `mut` parameters

DiamondFire's lists and dictionaries are typed collections, `DfList(T)` and `DfDict(DfString, V)` (questions 085, 098, 099). They are values: assigning one copies it. Indices start at 0; the compiler adds DiamondFire's 1.

```flang
comp Upgrade = struct { name: DfString, cost: DfNum };

// `mut`: the function changes the caller's variable (a DiamondFire variable parameter).
fn add_gear(mut gear: DfList(DfString), item: DfString) { gear.push(item); }

fn h(e: df.events.Join) {
    let mut gear = df.list(DfString);
    add_gear(mut gear, "sword");        // the call site marks `mut`
    gear.push("shield");                // methods that change the list take `mut self`
    let first = gear[0];                // unchecked: one block, unspecified if missing
    let maybe = gear.get(5);            // checked: `df.Option(DfString)`

    let mut levels = df.dict(DfString, DfNum);
    levels["speed"] += 1;
    let mut ups = df.list(Upgrade);     // a struct element is stored as a dictionary
    ups.push(Upgrade { name = "speed", cost = 10 });
    for u in ups { e.player().send("{u.name}: {u.cost}"); }
}
```

- **List methods:** `len`, `is_empty`, `get`, `push`, `insert`, `remove`, `pop`, `contains`, `index_of`, `clear`, plus `xs[i]` and `xs[i] = v`.
- **Dictionary methods:** `len`, `contains_key`, `get`, `remove`, `keys`, `values`, `clear`, plus `d[k]` and `d[k] = v`. Keys are `DfString`: DiamondFire keys dictionaries by text.
- **`mut` rules:** a `mut` argument must be a `let mut` variable, one of its fields, or a `mut` parameter. Nothing else in the same call may refer to it.
- **Storage:** a struct with one runtime field (like `df.Player`) is stored as that field's value. Other structs are stored as dictionaries keyed by field name.
- **Stored values (Question 100):** a per-player handle's value is a place. `profiles[p].gear.push(x)`, `coins[p] += 5` and `add_gear(mut profiles[p].gear, x)` change the stored variable directly, without copying it out and back. `handle.get(p)` is still a copy. Functions can return places too: `inline fn f(...) -> mut T` ending with a `mut` parameter, a storage variable or another such call.
- **Where the methods live:** they are flang code in the standard library (`std/df_core.fl`), found through `@lang("DfList", ...)` and `@lang("DfDict", ...)`.

### Enums

An `enum` is a closed set of named values ([Questions 045](design/045_Enums_and_tagged_unions.md), [108](design/108_DiamondFire_enum_runtime_representation.md)). On DiamondFire a runtime enum value is stored as its value: an `UpgradeId` variable holds `"tank"`, not a position. Reordering or adding options never changes saved data, and `match` must cover every option.

```flang
comp UpgradeId = enum DfString {
    Helmet = "helmet";
    Fins = "fins";
    Tank = "tank";
};
comp LastBought = df.PerPlayer(UpgradeId) { name = "last_bought", saved = true };

let id: UpgradeId = .Tank;
LastBought.set(p, id);                       // stores "tank"
let price: DfNum = match id { .Helmet => 100, .Fins => 250, .Tank => 1000 };
p.send("{id}");                              // tank
match UpgradeId.from(command_text) {         // Option(UpgradeId)
    .Some(id) => buy(p, id),
    .None => p.send("<red>No such upgrade"),
}
```

- **Value types:** an enum's values are `DfString` or `DfNum` constants, and they must all differ.
- **`id.value()`** gives the value as a `DfString` or `DfNum`. `==` compares two enum values.
- **`T.from(value)`** checks raw text, from a command or an old save, against the options. A saved value whose option was removed matches nothing, so migrate it through `from`.
- **Tag options:** the std uses `DfString` enums for DiamondFire tags chosen per call, such as `df.BossBarColor`: `p.boss_bar("Oxygen", o, max, 1, .Blue)`. A runtime value works too. The compiler copies it into a local variable that drives the tag, and DiamondFire falls back to the tag's default when the text names no option. In `@dfir`, write such a tag as `tags("Bar Color" = color, ..default)`.

### Data tables

Game data such as the upgrade list is written once in source as a compile-time `List(T)` (questions 086, 101–103):

```flang
comp Upgrade = struct { name: DfString, price: DfNum, growth: DfNum };
comp UPGRADES: List(Upgrade) = [
    Upgrade { name = "Oxygen Tank", price = 50, growth = 1.15 },
    Upgrade { name = "Fins", price = 120, growth = 1.25 },
];

fn open_shop(p: df.Player) {
    @for u in UPGRADES { p.send("{u.name}: {u.price}"); }   // unrolled: constants in each copy
}
fn price_in_slot(slot: DfNum) -> DfNum { UPGRADES[slot].price }  // runtime index
```

- **Compile-time lists:** `[a, b]` has type `List(T)`. Lists offer `len()`, `xs[i]` and `xs + ys`, and `push` on a `comp mut` binding. Their elements must be known during compilation.
- **`@for`:** generates its body once per element; a plain `for` over a compile-time list is an error that suggests `@for`.
- **Runtime indexes:** `UPGRADES[slot]` with a runtime `slot` builds a DiamondFire list of each field it reads, where it is used: two blocks per field, and fields that are never read cost nothing. The elements need DiamondFire types (`DfNum`, `DfString`, unions of those) for this.

### Menus and items

Inventory menus are opened per player, filled slot by slot, and answered through the `ClickMenuSlot` event. Slots count from 0, 9 per row. Items are changed in place with `DfItem`'s methods, one Set Variable block each, so the item needs a `let mut` variable:

```flang
fn open_shop(p: df.Player) {
    p.open_menu("<gold>Shop", 3);                     // 3 or 6 rows
    let mut forge = df.item("anvil");
    forge.set_name("<gold>Forge");
    forge.add_lore("<gray>Buy upgrades");
    forge.set_tag("do", "forge");
    forge.hide_details();
    p.set_menu_item(13, forge);
}
fn on_click(e: df.events.ClickMenuSlot) {
    match e.clicked_tag("do") {
        .Some(action) => { if action == "forge" { open_forge(e.player()); } }
        .None => {}                                  // a label: no tag
    }
}
```

- **Items:** `DfItem` has a method for every item action in DiamondFire's action dump, generated by `scripts/gen_df_items.py` into `std/df_items.fl`. Setters change the item in place (`set_name`, `add_lore`, `set_count`, `set_durability`, `set_rarity(.Epic)`, `set_model`, ...). A plural DiamondFire argument ("Styled Text(s)") takes a `DfList`, written as a literal where one is expected: `item.add_lore(["<gray>Buy", "<gray>Level {n}"])` ([Question 112](design/112_List_literals_as_runtime_lists.md)). Common ones also take one value: `add_lore_line`. Getters drop the "get" (`name()`, `lore()`, `count()`, `durability(.GetRemaining)`, ...). Tags become enum parameters. `set_tag`, `tag`, `set_glowing` and `hide_details` (hides the lines Minecraft adds) are written by hand. The std marks them all as `DfItem`'s methods with `@lang("DfItem", struct { ... })`.
- **Telling buttons apart:** tag each button with what it does and read the tag on click, rather than decoding slot numbers. The layout can then change freely, and an untagged item does nothing. `item.tag(name)` returns an `Option`; DiamondFire's own `0` for a missing tag becomes `.None`.
- **Players:** `open_menu`, `set_menu_item` (redraws a slot of the open menu without reopening it), `close_menu`, `give`.
- **Click events:** `clicked_item()`, `clicked_tag(name)`, `slot()`, `click_type()` (`"left"`, `"shift_right"`, ...) and `is_right_click()`. Items can't be taken out of a menu.

### Entities

Each kind of entity has its own type ([Question 105](design/105_DiamondFire_entity_types.md)): `ItemDisplay`, `BlockDisplay`, `TextDisplay` and `Interaction`, each a wrapper around the entity's UUID. Traits give the shared methods, so a method exists only on the kinds it works with:
- **`Entity`** (every kind): `remove`, `exists`, `location`, `teleport`, `set_velocity`, `set_name`, `set_glowing`, `set_gravity`, and custom tags with `set_tag`, `has_tag`, `tag` (an `Option`) and `remove_tag`.
- **`Display`** (item, block and text displays): `set_scale`, `set_translation`, `set_billboard`, `set_view_range`, `set_brightness`, `set_teleport_duration`.

```flang
comp ent = df.entities;
fn drop_pearl(spot: DfLocation) {
    let shown = ent.spawn_item_display(spot, df.item("player_head"));   // ent.ItemDisplay
    shown.set_scale(0.6, 0.6, 0.6);
    let hitbox = ent.spawn_interaction(spot, 1, 1);                     // ent.Interaction
    hitbox.set_tag("dive.item", "pearl");
    hitbox.set_tag("dive.display", shown.uuid());
    // shown.set_size(1, 1);   // error: `ItemDisplay` has no member `set_size`
}
fn on_click(e: df.events.ClickEntity) {
    let target = e.entity();                   // ent.AnyEntity: only the Entity methods
    match target.tag("dive.item") {
        .Some(id) => { e.player().send("You grabbed {id}"); target.remove(); }
        .None => {}
    }
    match target.as_kind(ent.Interaction) {    // If Entity → Is Type
        .Some(hitbox) => { hitbox.set_size(2, 2); }
        .None => {}
    }
}
```

- **Spawning** returns the precise type; its UUID comes from the last-spawned entity.
- **Unknown entities:** `e.entity()` (ClickEntity, LeftClickEntity) and `ent.by_uuid(uuid)` give an `AnyEntity`; `as_kind` narrows it.
- **Each action** selects the entity by UUID, acts, and resets the selection.

### Player data in buckets

Per-player saved variables (`df.PerPlayer`) all stay loaded for every player who ever joined, and share a 10 MB budget. Past it, the plot's whole save fails. Bucket variables ([Question 107](design/107_DiamondFire_bucket_variables.md)) load and save one bucket at a time, in a namespace you set up on the plot. A struct type is a bucket's contents, and each field is one variable in the bucket:

```flang
comp Profile = struct { created: bool, max_oxygen: DfNum, money: df.Big };
comp ActiveSlot = df.PerPlayer(DfNum) { name = "active_slot", saved = true };
comp prof = df.PlayerBucket(Profile) { namespace = "divegame", slot = .Some(ActiveSlot) };

fn on_join(e: df.events.Join) {
    let p = e.player();
    match prof.load(p) {                         // bucket "<uuid>-<slot>"
        .Ok => {}
        .Err(why) => { p.send("<red>Could not load your save: {why}"); return; }
    }
    if !prof[p].created {
        prof[p] = Profile { created = true, max_oxygen = 100, money = df.big(0) };
    }
}
fn on_leave(e: df.events.Leave) { _ = prof.save_unload(e.player()); }

prof[p].max_oxygen += 5;                         // anywhere, once loaded
```

- **Keys:** `df.PlayerBucket` keys a player's bucket `"<uuid>-<slot>"`, or `"<uuid>"` with `slot = .None`. `df.BucketStore(T) { namespace }` takes any key: `store.load(key)`, `store[key].field`.
- **Results:** `load`, `save` and `save_unload` return `.Ok` or `.Err(reason)`, with DiamondFire's reason (`"active_lock"`, `"unknown_namespace"`, `"no_access"`, `"loaded_buckets_limit_reached"`, ...). `prof.switch(p, slot)` saves and unloads the current slot, then loads the other.
- **Load before use:** a variable of a bucket that isn't loaded reads 0, and writes to it are lost.

### Long code lines

No template is longer than 300 Minecraft blocks ([Question 104](design/104_Long_DiamondFire_code_lines.md)). A longer line has runs of its blocks moved into new functions named after it (`draw_main~1`, `draw_main~2`, ...), each called where the run was. The build lists each line's length (`draw_main  132 blocks, 280 long`).
- **Length:** counted as Hypercube counts it. A code block is 2 blocks long, a condition, `repeat` or `else` is 1, an opening bracket 1 and a closing bracket 2.
- **Variables:** a moved run shares the line's variables through variable parameters, so DiamondFire passes them by reference. At most 27 are shared per run, the size of a chest.
- **What stays:** a `return` from a function stays in that function, and a `break` or `continue` stays with its loop. An `if` or loop too long for one function is split from inside.

## Repository layout

- `crates/flang` — compiler library and `flang` CLI.
- `crates/flang-lsp` — language server (`flang-lsp`), built on the compiler's analysis.
- `editors/intellij` — IntelliJ Platform plugin (RustRover, IntelliJ IDEA, and other 2025.2+ IDEs).
- `mod/` — `flang-link`, a Fabric mod that places templates on your plot (`flang build --place`).
- `plot-tests/` — programs that verify the compiler's output on a real plot.
- `design/` — language design questions and decisions.
- `examples/` — example programs.

## Editor support

The language server re-runs the compiler's staged analysis on the file whose `build` reaches the edited file. It reports:
- diagnostics, including errors in functions, `inline fn`s and struct methods that `build` does not reach, and errors inside the standard library shown at your call site. After an error, analysis continues with the next statement, so one pass reports every independent error in a function. Diagnostics are recomputed 250 ms after you stop typing;
- quick fixes for "did you mean" suggestions (names, members, `@dfir` actions), discarding an unused value with `_ =`, and wrapping a plain number in `@num(...)` where a `DfNum` is expected;
- a size above each event handler and function ("event Join · 6 blocks, 14 long"): its code blocks and its length in Minecraft blocks, noting lines that the build will split. Clicking it opens the DiamondFire code that line compiles to;
- parameter hints while typing a call, and inferred types after `let` names;
- completion and hover docs inside `@dfir`: block names, actions, game values, targets, tags and tag options, from the bundled action dump;
- hover with the types and compile-time values the compiler computed, plus `//` doc comments;
- go to definition, including into the standard library;
- find usages;
- completion for members, names in scope, and `@` built-ins. Inside a function with `comp` parameters that nothing calls yet, completion falls back to the names in scope, members of file-level names (`df.`), and members of locals with a written type (`p.` for `p: df.Player`);
- the file structure.

```bash
cargo build -p flang -p flang-lsp           # the plugin finds target/debug/* in the open project
cd editors/intellij && ./gradlew buildPlugin  # build/distributions/flang-intellij-0.1.0.zip
```

Install the zip with *Settings → Plugins → ⚙ → Install Plugin from Disk*. The plugin adds:
- syntax highlighting, including inside `{...}` interpolations;
- brace matching and commenting;
- the language server features above, through the platform's built-in LSP client;
- *Tools → flang: Build / Build and Send to DiamondFire*.

When the executables are not in the project's `target/` directory, on `PATH`, or in `~/.cargo/bin`, set their paths under *Settings → Languages & Frameworks → flang*. `./gradlew runIde` starts a sandbox IDE with the plugin installed.
