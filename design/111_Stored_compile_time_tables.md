# Question

Where does the runtime copy of a compile-time table live, and how are values that have no fixed shape, such as a list of effects per upgrade, stored at runtime?

Asked 2026-12-03, from looping over an upgrade's effects:

```flang
comp UPGRADES: EnumTable(UpgradeId, Upgrade) = [ .IncreasedOxygen => Upgrade { effects = [Effect.ExtraOxygen(25), ...], ... }, ... ];

for effect in UPGRADES[id].effects { ... }      // id known only at runtime
```

**What is already decided:**
- **Runtime lookups** ([Question 103](103_Runtime_copies_of_compile_time_tables.md)): runtime code may look up a compile-time table with a runtime key. The compiler chooses the runtime form, and so far built it where it was used: a list per field, rebuilt at every lookup.
- **Collections** ([Question 085](085_DiamondFire_lists_and_dictionaries.md)): a struct or union element of a DiamondFire list is stored as a dictionary.

Building at the point of use cannot store an entry's own list (`effects`): that would be a list of lists per lookup.

Your proposal: build every constant once into game variables at Plot Startup, before any user code runs, and read them anywhere. Nothing changes them.

# Research

- [Question 103](103_Runtime_copies_of_compile_time_tables.md), [Question 110](110_Compile_time_maps.md) (enum tables), [Question 085](085_DiamondFire_lists_and_dictionaries.md), [Question 071](071_DiamondFire_global_state_and_atomicity.md) (game variables).
- Hypercube `GameStartupHandler.startGame` (DiamondFire server source): Plot Startup runs synchronously inside the first player's join, before the game handles that player. So startup code without waits finishes before any Join handler or loop.
- [Rust reference: static items](https://doc.rust-lang.org/reference/items/static-items.html): one location initialised before the program runs, never written (without `mut`). This is the model here: one stored copy instead of a copy at each use.
- [C++: static initialization order](https://en.cppreference.com/w/cpp/language/siod): initialising constants in an unspecified order before `main` causes bugs. Here the compiler emits all of it as one block at the start of Plot Startup, so the order is fixed.

# Answers

## A. Stored once at Plot Startup, one variable per entry field

Each table looked up with a runtime key is stored at Plot Startup in unsaved game variables named `~const/<table>/<key>.<field>`. The startup code runs before the program's own Plot Startup code. A lookup reads the variable by name, with the key in the name (`~const/UPGRADES/%var(key).name`), so it needs no search. A compile-time list inside an entry is stored as a DiamondFire list of its elements, with struct and union elements as dictionaries (Question 085). No single variable holds the whole table, which keeps each one small.

## B. Like A, one variable per entry

`~const/UPGRADES/oxygen` holds the whole entry as a dictionary, and reading a field is a `GetDictValue`. This gives fewer variables, but each field read costs a block.

## C. Keep building at the use (Question 103 as implemented), no nested lists

No startup state. Values with nested lists can't be looked up at runtime.

# Selected answer

**A, with qualification.** Chosen 2026-12-03. You asked for one variable per entry under `~const/...` and left the exact form to Claude. One variable per entry *field* (A) costs no block to read a field, while B costs a `GetDictValue` per field.

- **When the code is updated:** tables aren't rebuilt when new code is uploaded while the plot is running. They keep their old values until the plot restarts. Ignored for now; may come back later.
- **Startup cost and code length** are accepted.
- **Order:** the program's own Plot Startup handler runs after the tables are stored.
- **Only what is needed:** only tables looked up with a runtime key are stored, which needed no extra machinery. Constants read only at compile time cost nothing at runtime.
- **Lists:** compile-time lists indexed by a runtime number still use the per-use form of Question 103.
- **A compile-time `List(T)` read at runtime is a `DfList(T)`:** it can be looped over with `for`, and its elements decode as in Question 085.
