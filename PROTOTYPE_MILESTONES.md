# Flang prototype milestones

**Status:** milestones 0 through 17 complete and verified in game. Milestone 18 is implemented and passes artifact tests; its templates still need an in-game check. The user tested the Sneak, Action Bar, click-counter, Teleport, Play Sound, UUID game-value, UUID helper, double-health, native-return, and struct plots and confirmed that they work. The user also placed the three-setting example's Join and Function templates on a live DiamondFire plot and confirmed that joining displayed the expected message. Selected syntax is recorded in `design/001_Design.md`; deferred cleanup is tracked in [DEFERRED_CHANGES.md](DEFERRED_CHANGES.md).

## First vertical slice

Prove that one flang frontend can evaluate a compile-time `build` function, emit a PC executable, and emit DiamondFire code. The initial source subset is deliberately small: integer and boolean literals, string literals, local bindings, named functions, calls, `if`, arithmetic, compile-time conditions, and a compile-time build entry. Heap allocation, full borrowing, traits, generated parameter lists, `Any`, and concurrency are later work.

The current workspace has a working CLI shell, syntax parser, type checker, compile-time build planner, initial host I/O calls, a native PC backend, and an initial DiamondFire template backend. The DF API spellings are provisional.

## 0. Compiler CLI shell (complete)

Add a `flang` CLI with `check`, `build`, `--target pc|df`, and clear errors for missing files or unsupported options. Keep the implementation split into frontend, compile-time, and backend modules from the start.

**Observable result:** `flang --help` shows `check` and `build`; invalid commands, targets, and source paths fail predictably. The CLI smoke test runs without network or target tools.

## 1. Parse and inspect a small program (complete)

Implement tokenization and parsing for the first-slice syntax, including `comp build = comp fn() { ... }`. Preserve source spans and expose `--dump-ast` for inspection. Add examples containing both valid syntax and one malformed call or block.

**Observable result:** `flang check --dump-ast examples/hello.fl` prints a structured AST; a malformed source reports a line and column. Parsing itself does not execute the source program.

## 2. Resolve names and type-check the small core (complete)

Check functions, calls, `i32`, `bool`, unit, string literals, `if`, and arithmetic. Distinguish compile-time-known function bindings from compile-time-only function values, and reject runtime calls to the latter. Reject mismatched branches, unknown names, and wrong call arity. Use one typed representation for later evaluation and both runtime backends. Restrict early strings to literals so this milestone does not require heap or ownership implementation.

**Observable result:** `flang check` accepts a valid fixture and rejects each deliberate type error with a useful source location.

## 3. Execute the compile-time build entry (complete)

Interpret the typed subset at compile time. Invoke the root's compile-time-only `build` function, held in a compile-time-known binding, once per requested build. Make provisional `BuildContext` data available to it; the parameter or lookup mechanism remains open. Let it inspect the selected target and register a PC entry or a DF handler. Emit an inspectable build plan before generating target code.

**Observable result:** `flang build --target pc --emit-plan examples/app.fl` lists the registered PC entry; the DF command lists its event handler. A target-specific compile-time branch selects only its applicable registration.

The current zero-argument `build` entry obtains target context through provisional intrinsics: `build_target()`, `register_pc_entry(function)`, and `register_df_handler(event, function)`. Ordinary `if` inside `comp fn` runs during compilation, including when its condition calls a user function or reads host input. Explicit `comp if` in mixed-stage code still has limited condition evaluation. `check --target pc|df` supplies target context for checking.

A later API may pass a `BuildContext` parameter with variants such as `.DiamondFire(df)` and `.Native(nt)`, allowing target-specific registration through the context. [Question 065](design/065_Program_entrypoints.md) records the conceptual sketch; its annotation and exact API are still open.

## 4. Demonstrate host side effects during compilation (complete)

Expose an initial host API to the compile-time evaluator for files, environment values, and launching a process. Keep it open for later host APIs and native interoperation; this milestone proves that compile-time code is not restricted to pure evaluation. Run the build entry on each requested build as [Question 067](design/067_Comptime_execution_and_caching.md) requires.

**Observable result:** a build fixture launches a small local helper or reads a changing host input; the helper's result can allow or reject compilation. Repeating the build repeats the interaction. The fixture needs no graphical game.

The prototype currently exposes `host_read_file(path)`, `host_write_file(path, text)`, `host_env(name)`, `host_run(program)`, and `fail_build(message)` to compile-time functions. Relative file and executable paths resolve from the source file's directory; a bare executable name uses the host's `PATH`. The API names, process arguments, richer result types, and additional host facilities remain open. [The host-input test](tests/host_inputs.rs) verifies that changing file and environment values changes the build result and that a helper process runs on each requested build.

## 5. Produce and run one PC executable (complete)

Lower the typed representation to one native backend. Use Cranelift first for the Rust prototype; LLVM can be added behind the same target-independent frontend later. Start with a registered entry returning an exit status, then add a passed output capability for a visible message.

**Observable result:** `flang build --target pc examples/app.fl` writes an executable that runs and returns the expected status or output. Its result agrees with compile-time evaluation for shared pure operations.

The prototype now emits a native object with Cranelift and links it with the host `cc` command. `--output PATH` selects the executable path; otherwise the compiler uses the source path without its `.fl` extension. A PC entry may take no parameters or one `PC_IO` parameter and must return `i32`. The provisional `pc_print(io, text)` operation writes a literal or local string through that capability. [The native example](examples/native_hello.fl) prints a line and exits with status 42; [the native tests](tests/native_build.rs) also check a runtime branch and exact constant arithmetic.

This backend currently supports reachable direct calls, scalar parameters and results, local strings passed to `pc_print`, arithmetic, comparisons, blocks, and runtime `if`. General string parameters and results, function values and indirect calls, explicit `comp if` in runtime code, richer runtime types, and DiamondFire output remain for later milestones. `pc_print` currently performs one host write without reporting partial writes or I/O errors.

## 6. Emit a minimal DiamondFire artifact (complete)

Lower one registered event handler with basic literals, calls, conditions, and one host action. Keep `DfNum`, `DfString`, and other native types provisional; add only the native primitive required by the example. Serialize each resulting DF code line as a template and emit a list of item NBT payloads. Use [Terracotta's template serialization](https://github.com/Owlfroggy/terracotta/blob/main/src/compiler/codeCompiler.ts) as a reference for the code payload. Verify the current DF template item wrapper against a known working item before finalizing the output format.

**Observable result:** `flang build --target df examples/app.fl` writes a list of template item NBT payloads. Importing the items, placing the templates, and triggering the event produces the expected visible action.

The prototype now accepts `player_join` and `plot_startup` registrations. The provisional `DF_PLAYER` capability is passed to a `player_join` handler, and `df_send_message(player, text)` lowers to a DiamondFire `SendMessage` player action. [The DF hello-world example](examples/df_hello.fl) calls a helper from a join handler. Run `cargo run -- build --target df examples/df_hello.fl` to write `examples/df_hello.df-items.json`; each array element contains full item SNBT and a `/give @s` command. `--output PATH` selects another location. This example emits two templates: a Join event containing a DF multiplication action, comparison, and Call Function block; and a separate Function template containing the message action. Ordinary `if` emits a DF condition and both branches; only `comp if` selects a branch during compilation. Arithmetic currently requires statically known numeric operands for range checking, but its actions execute at DF runtime. General DF runtime values, function parameters beyond the implicit `DF_PLAYER` context, and other DF actions still need lowering.

[The DF artifact test](tests/df_build.rs) decodes the generated gzip/Base64 payload and checks the separate event and function lines, multiplication, comparison, function call, message action, text item, item wrapper, and overflow rejection. The JSON block encoding follows [Terracotta's code compiler](https://github.com/Owlfroggy/terracotta/blob/c2886431f0fb69362c6e3fa48d64cb4d0bfd05ea/src/compiler/codeCompiler.ts), [block serializer](https://github.com/Owlfroggy/terracotta/blob/c2886431f0fb69362c6e3fa48d64cb4d0bfd05ea/src/compiler/codeBlock.ts), and [value serializer](https://github.com/Owlfroggy/terracotta/blob/c2886431f0fb69362c6e3fa48d64cb4d0bfd05ea/src/compiler/codeValue.ts). Action names and item versions were checked against [its action dump](https://github.com/Owlfroggy/terracotta/blob/c2886431f0fb69362c6e3fa48d64cb4d0bfd05ea/src/data/actiondump.json). The item wrapper follows a [published DF template item example](https://github.com/Desyncfy/dfScreenCap#dfcode). The user confirmed that the corrected three-setting templates place on a live plot and that joining displays the expected message.

## 7. One program exercises all three settings (complete)

Use one root build function to register both a PC entry and a DF event handler. Both call the same small pure flang function, and the build function evaluates that function at compile time too. Add a regression fixture for the agreed cross-target behavior and target-specific rejection of an unavailable operation.

**Observable result:** the compile-time value, PC executable result, and DF event behavior agree for the shared function. The compiler emits a clear target error for a deliberately unsupported operation.

[The three-setting example](examples/three_settings.fl) calls `answer()` from the compile-time `build` function, the PC entry, and the DF join handler. The build function rejects a changed answer, the PC executable exits with status 42, and the DF artifact has a separate `flang_answer` function template that multiplies 6 by 7 and writes its result through a variable-reference parameter. The join event passes its destination line variable in the Call Function chest, then checks that variable at runtime before sending its message. DiamondFire gives each function call a separate line-variable container, so a shared line-variable return slot cannot communicate with the caller. The function parameter's JSON omits `default_value`: the local DiamondFire parser treats a present null value as an object and fails to place that template. [The regression test](tests/three_settings.rs) checks the call argument and function parameter blocks and confirms that a DF call returning the currently unsupported `str` type reports a target-specific error. The user verified the corrected DF templates on a live plot and saw the expected Join message.

## 8. Playable DF click counter (complete)

[The click-counter example](examples/df_click_counter.fl) registers Plot Startup and Player Right Click handlers. The first initializes a named DF `GAME` variable; each right click increments it with one `+=` action and sends the current number to the selected player. `df_num(i32)` explicitly converts an ordinary integer to the provisional `DfNum` type. `df_game_set_num`, `df_game_increment_num`, `df_game_get_num`, and `df_send_num` are provisional DF-only operations, not general flang globals. `GAME` storage is shared across events on the plot and is unsaved across plot restarts. [Question 071](design/071_DiamondFire_global_state_and_atomicity.md) keeps the future global-state and atomicity rules open.

The backend now has a small internal DF action representation for ordered argument items and default tags, used for Set Variable arithmetic and Send Message. Source-level `#dfir` syntax and broad action validation remain future work. [The artifact test](tests/df_click_counter.rs) checks both event templates, game variable scope, increment action, and number message. Run `cargo run -- build --target df examples/df_click_counter.fl`, then `node scripts/send_df_items.mjs examples/df_click_counter.df-items.json` with CodeClient active to get both templates. Place them and restart the plot so Plot Startup initializes the counter. The user tested the plot in game and confirmed that right clicks work.

## 9. Source-level DiamondFire actions (complete)

Runtime flang functions now accept a provisional `#dfir` action expression. It lowers through the backend's action representation and validates block/action names, argument types and slots, and tag names/options against the [copied patch 9.0 DiamondFire action dump](actiondump.json). The four supported action categories are `player_action`, `game_action`, `set_var`, and `select_obj`; supported argument values are text, numbers, and number variable references. The existing Send Message builtin and `tags(..default)` now read default tags directly from that dump. [DFIR.md](DFIR.md) documents the syntax, provenance, and current limits. The spelling remains provisional under [Question 069](design/069_DiamondFire_low_level_IR.md).

[The Action Bar example](examples/df_action_bar.fl) increments a shared plot counter through a source-level `set_var "+="` and shows it through a source-level `player_action "ActionBar"`. The user confirmed that the example works in game. The source now explicitly selects the "Add spaces" option for Text Value Merging while inheriting other defaults. [The artifact test](tests/dfir_source.rs) checks the emitted actions and tags, rejects invalid actions and arguments, verifies that sign-name resolution chooses a padded non-legacy action, and checks warnings for legacy-only actions.

## 10. DiamondFire events from the action dump (complete)

The provisional `register_df_handler` string interface now accepts `player:SignName` and `game:SignName` for events present in the bundled [action dump](actiondump.json). The compiler validates event names during compile-time build planning, emits the exact current sign name, and rejects duplicate registrations even when one uses a compatibility alias. The old `player_join`, `player_right_click`, and `plot_startup` names still work. A player-event handler can currently take no parameter or one `DF_PLAYER` placeholder; game-event handlers take no parameter. This extends the prototype without deciding the final build API, player model, or event object design. [Question 072](design/072_DiamondFire_event_types.md) records the selected long-term direction of standard-library zero-sized event types.

[The Sneak example](examples/df_sneak.fl) registers `player:Sneak` and sends a message. [The artifact tests](tests/df_build.rs) check the event header, reject unknown events and duplicate aliases, and reject a player placeholder on a game event. Run `cargo run -- build --target df examples/df_sneak.fl`, then `node scripts/send_df_items.mjs examples/df_sneak.df-items.json` with CodeClient active. The user placed the template and confirmed that Sneak works in game.

## 11. DiamondFire location item and Teleport (complete)

The provisional `DfLocation` value and `df_location(x: i32, y: i32, z: i32)` constructor support a first `LOCATION` argument in source-level `#dfir`. Coordinates must currently be statically known. The backend emits Hypercube's `loc` item shape with `isBlock: false`, plot-relative coordinates, zero pitch and yaw, and item version 0. [Question 073](design/073_DiamondFire_locations.md) keeps the final location type, coordinate spaces, orientation, and fractional/dynamic values open.

[The Teleport example](examples/df_teleport.fl) registers Player Right Click and teleports the current DF selection to plot coordinates `(10, 80, 10)`. [The artifact test](tests/df_build.rs) checks the item shape and tag presence and rejects a number in a `LOCATION` slot. Run `cargo run -- build --target df examples/df_teleport.fl`, then `node scripts/send_df_items.mjs examples/df_teleport.df-items.json` with CodeClient active. The user placed the template and confirmed that right-click Teleport works in game.

## 12. DiamondFire sound item and Play Sound (complete)

The provisional `DfSound` value and `df_sound(id: str)` constructor support the `SOUND` argument in source-level `#dfir`. The constructor currently accepts a statically known Minecraft sound ID present in the bundled action dump. The backend emits Hypercube's `snd` item with pitch and volume `1.0`; it reads the item version and sound mapping version from the dump. [Question 074](design/074_DiamondFire_sounds.md) keeps the final sound API, custom keys, variants, pitch, and volume open.

[The Play Sound example](examples/df_sound.fl) registers Player Right Click and plays `minecraft:block.note_block.pling` for the current selection. [The artifact test](tests/df_build.rs) checks the item data, versions, and Sound Source tag, and rejects an unknown sound ID. Run `cargo run -- build --target df examples/df_sound.fl`, then `node scripts/send_df_items.mjs examples/df_sound.df-items.json` with CodeClient active. The user placed the template and confirmed that right-click Play Sound works in game.

## 13. Runtime DiamondFire game values (complete)

The provisional `#dfir game_value "Name" args()` form creates a typed DF runtime value instead of emitting an action block. The compiler uses the bundled action dump's return type to map `TEXT` to `DfString`, `NUMBER` to `DfNum`, and `LOCATION` to `DfLocation`; it emits a `g_val` item with target `Default` and the dump's item version when an action consumes the value. This establishes a dynamic value path while the final stdlib event, player, and game-value APIs remain open in [Question 075](design/075_DiamondFire_game_values.md).

[The UUID example](examples/df_uuid.fl) registers Player Join and sends the joining player's UUID through `#dfir player_action "SendMessage"`. [The artifact test](tests/df_build.rs) checks that the UUID remains a `g_val` code item inside the runtime action and rejects an unknown game value. Run `cargo run -- build --target df examples/df_uuid.fl`, then `node scripts/send_df_items.mjs examples/df_uuid.df-items.json` with CodeClient active. The user placed the template and confirmed that the UUID message appears in game.

## 14. Ordinary DiamondFire function arguments (complete)

Runtime helpers can now take `str`, `DfString`, `i32`, `DfNum`, `DfLocation`, and `DfSound` arguments. The caller puts each value in the Call Function chest, and the Function header declares a matching typed parameter. Hypercube copies each value into the callee's own line-variable container. A returned `i32` continues to use a variable-reference parameter in slot zero; ordinary arguments follow it. The provisional single `DF_PLAYER` parameter still denotes the implicit player context. Mixed `DF_PLAYER` and ordinary parameters are not supported yet.

[The UUID helper example](examples/df_uuid_helper.fl) passes text and the runtime UUID game value to a separate `show_uuid` function, which sends the message using its parameter line variables. [The artifact tests](tests/df_function_args.rs) check the caller chest, Function header, callee references, and numeric result-slot ordering. Build it with `cargo run -- build --target df examples/df_uuid_helper.fl`, then send the generated items through `node scripts/send_df_items.mjs examples/df_uuid_helper.df-items.json` with CodeClient active. The user placed both templates and confirmed that the UUID message appears in game. General aggregate parameters, non-`i32` returns, and the final stdlib `Player` API remain later work.

## 15. Runtime DiamondFire number arithmetic (complete)

The DF target now accepts `+`, `-`, `*`, `/`, unary `-`, and ordering comparisons on `DfNum` values. Arithmetic emits Set Variable actions that read runtime game values or function parameters and write temporary line variables; comparisons emit DF conditions. The compiler still requires matching operand types, so `df_num(i32)` remains the explicit boundary from `i32`. The existing `i32` path still requires statically known operands for its range checks. A literal zero divisor is rejected during lowering; dynamic division follows DiamondFire's runtime behavior. The exact range, precision, and arithmetic semantics of `DfNum` remain open in [Question 036](design/036_DiamondFire_native_types.md).

[The double-health example](examples/df_double_health.fl) reads the selected player's `Current Health` game value, passes it to a helper, multiplies it by `df_num(2)`, and sends the result on Player Right Click. [The artifact tests](tests/df_function_args.rs) check the runtime game value in the Call Function chest, numeric parameter, arithmetic action, resulting message, other arithmetic operators, ordering condition, and mixed-type rejection. Run `cargo run -- build --target df examples/df_double_health.fl`, then `node scripts/send_df_items.mjs examples/df_double_health.df-items.json` with CodeClient active. The user placed the templates and confirmed that right-click shows the expected result in game.

## 16. DiamondFire native function returns (complete)

Separate DF functions may now return `DfNum`, `DfString`, `DfLocation`, and `DfSound` as well as `i32`. The caller passes a line-variable reference in output slot zero; the callee assigns the result to that reference and returns. Ordinary inputs follow the output slot. A returned number stays usable by numeric actions, while the other native results stay usable as DF code items. General `str` returns and aggregates remain unsupported. This extends the prototype calling convention without deciding native type representation or the eventual standard-library API.

[The native-returns example](examples/df_native_returns.fl) uses one helper to double current health and another to return the player's UUID. Its Right Click handler sends both results. [The artifact tests](tests/df_function_args.rs) verify output references, typed inputs, callee assignment, downstream use, and that location and sound returns feed their matching actions. Run `cargo run -- build --target df examples/df_native_returns.fl`, then `node scripts/send_df_items.mjs examples/df_native_returns.df-items.json` with CodeClient active. The user placed all three templates and confirmed that right-click shows the expected message in game.

## 17. Named value structs (complete)

The selected syntax is `comp Name = struct { field: Type, ... }` and `Name { field = value, ... }`; the prototype reads fields with `.field`. Type checking rejects missing, unknown, and duplicate fields and recursive value structs. Empty and nested structs work. Compile-time evaluation can construct values and read their fields. The PC backend flattens struct values into function parameters and results; the DF backend flattens struct parameters into Function chest values in declaration order. Mutable fields, methods, borrowing, layout control, and inferred `.{ ... }` construction remain later work. [Question 076](design/076_Struct_declaration_and_construction_syntax.md) records the selected syntax and open design details.

[The PC example](examples/native_struct.fl) constructs a two-field struct, evaluates a struct function at compile time, returns a struct from a native helper, and passes it into another native function; the executable exits with status 42. [The DF example](examples/df_struct.fl) constructs a two-field snapshot from runtime UUID and health game values, passes it to a helper, and sends both fields on Player Right Click. [The tests](tests/struct_values.rs) check the PC result, nested and empty structs, DF argument slots and Function parameters, and field diagnostics. Run `cargo run -- build --target df examples/df_struct.fl`, then `node scripts/send_df_items.mjs examples/df_struct.df-items.json` with CodeClient active. The user placed both templates and confirmed the right-click message in game.

## 18. DiamondFire struct returns (implemented; in-game check pending)

DF functions now return a struct through one variable-reference output parameter per supported leaf field, recursively in declaration order. Zero-field structs need no output slots. Ordinary function inputs follow the output slots, and the backend enforces the 27-slot Function chest limit. Each returned leaf remains a caller line variable and can be read, passed to another function, or used in a DF action. The existing scalar return convention remains one output slot. Struct fields that cannot currently be encoded as DF return values still produce a target-specific error.

[The struct-return example](examples/df_struct_returns.fl) returns a `Snapshot` containing the selected player's UUID and health, then passes it to a separate `show` function on Player Right Click. [The artifact tests](tests/struct_values.rs) check output references, assignments, declaration order, downstream use, nested and empty results, and the ordering of outputs before inputs. Run `cargo run -- build --target df examples/df_struct_returns.fl`, then `node scripts/send_df_items.mjs examples/df_struct_returns.df-items.json` with CodeClient active. Place all three templates and right-click to check the result in game.

## After the first vertical slice

Add the second PC backend, ordinary aggregate types and ownership, richer compile-time reflection, traits and generic specialization, generated runtime signatures, fuller DF-native types, and library/module behavior in separate milestones. These are selected language directions but are not required to establish the first three-setting path.

## Implementation notes

The PC smoke test checks an exit status first, then a visible message through a passed writer capability. The DF smoke test uses template item NBT that can be supplied through `/give`. Before emitting final item data, inspect an item from the currently running DiamondFire version to confirm the item wrapper and command syntax.
