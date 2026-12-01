# Provisional DiamondFire action syntax

`#dfir` emits one DiamondFire action inside a runtime function. It is available when building for `--target df`.

```flang
#dfir player_action "ActionBar"
    args("Plot clicks:", count)
    tags(..default);
```

The first name is a DiamondFire block identifier, followed by the action's sign name. The compiler matches sign names without surrounding spaces, then chooses the non-legacy action with the most surrounding spaces in the action dump. It emits that exact sign name, including spaces. If only a legacy action matches, the compiler warns and names its replacement when the dump provides one. `args(...)` lists code items in chest order. `tags(..default)` fills the action's tag defaults. Override one by its exact name and option:

```flang
#dfir player_action "ActionBar"
    args("Hello")
    tags("Text Value Merging" = "Add spaces", ..default);
```

The current source form recognizes `player_action`, `game_action`, `set_var`, and `select_obj` actions in the bundled [action dump](actiondump.json). Text literals, `i32`, and `DfNum` values can be passed where the action accepts text, component, or number arguments. A provisional `DfLocation` value can be passed to a `LOCATION` slot; `df_location(x, y, z)` currently constructs one from statically known `i32` plot coordinates with zero pitch and yaw. A provisional `DfSound` value can be passed to a `SOUND` slot; `df_sound("minecraft:block.note_block.pling")` currently accepts a statically known built-in ID from the action dump with default pitch and volume. A `VARIABLE` slot needs an actual DF variable reference, such as `df_game_get_num("clicks")`; passing `df_num(1)` there fails during lowering. Argument types and count, action names, tag names, tag options, and tag slots are checked during compilation. The source form requires `..default` unless every tag is given explicitly. It emits actions for DiamondFire's **current selection**; `DfPlayer` selection wrappers are still future work. [Question 073](design/073_DiamondFire_locations.md) keeps location semantics open; [Question 074](design/074_DiamondFire_sounds.md) keeps sound construction open.

A provisional `#dfir game_value "UUID" args()` expression reads the default target's UUID at DF runtime and has type `DfString`. The compiler checks its name and return type against the action dump. Game values currently take no explicit target argument, and only `TEXT`, `NUMBER`, and `LOCATION` return types are supported. [Question 075](design/075_DiamondFire_game_values.md) keeps the final targeting and standard-library API open.

The `args()` suffix is inherited from actions even though a game-value item has no action arguments or tags. [Deferred cleanup](DEFERRED_CHANGES.md) records this and the need for a target-selection form.

The bundled action dump was copied byte-for-byte from `/home/finn/.local/share/ModrinthApp/profiles/26.3/codeclient/actiondump.json` (patch 9.0; SHA-256 `e3108dbca0bed473c0e3e8ea33e06501d47f9232d7a82bfd0861ce85fcb214b7`). The compiler reads this file directly and takes each action's tag slots and `defaultOption` values from it. [DiamondFire's code-item documentation](https://www.mcdiamondfire.com/docs/dev/code-item-changes/) describes action-dump versioning. A successful compile still needs an in-game placement check. The source form does not yet support items, vectors, or control-flow blocks.

## Runtime function arguments

Ordinary DF helper functions can take `str`, `DfString`, `i32`, `DfNum`, `DfLocation`, and `DfSound` values. Calls pass them in chest order. The Function template declares typed parameters and reads them as line variables, so values survive the function call. For example, [the UUID helper](examples/df_uuid_helper.fl) passes a runtime UUID game value to `show_uuid(prefix: str, uuid: DfString)`. An `i32` return uses a variable-reference output parameter before the ordinary inputs in the chest. The user confirmed that the UUID helper works in game.

Helpers can return `i32`, `DfNum`, `DfString`, `DfLocation`, or `DfSound` through a variable-reference output parameter in slot zero. The callee writes the result before returning; the caller then reads its own line variable. [The native-returns example](examples/df_native_returns.fl) returns a doubled `DfNum` and a `DfString` UUID from separate helpers. General `str` and aggregate returns remain future work.

Named value structs can group `str`, `i32`, `DfNum`, `DfString`, `DfLocation`, or `DfSound` values for a DF helper. The compiler passes their fields in declaration order through the Function chest, including fields inside nested structs; the callee reads them as line variables. A struct return uses one variable-reference output per supported leaf field before any inputs. [The snapshot example](examples/df_struct.fl) passes a struct into a helper, while [the struct-return example](examples/df_struct_returns.fl) returns one and passes it onward. Methods are not lowered on DF yet.

`DfNum` values support runtime arithmetic (`+`, `-`, `*`, `/`, and unary `-`) and ordering comparisons. The compiler emits DF actions for arithmetic, including when an operand comes from a game value or a function parameter. Use `df_num(i32)` to convert an ordinary integer explicitly; mixed `i32` and `DfNum` expressions are rejected. [The double-health example](examples/df_double_health.fl) demonstrates this path. The exact `DfNum` range, precision, and dynamic division behavior are still open in [Question 036](design/036_DiamondFire_native_types.md).

Try [the Action Bar plot](examples/df_action_bar.fl):

```bash
cargo run -- build --target df examples/df_action_bar.fl
node scripts/send_df_items.mjs examples/df_action_bar.df-items.json
```

Place both templates, restart the plot to initialize its counter, and right-click. The count should appear in the Action Bar.

## Prototype event registration

The compile-time build function can register event sign names from the bundled action dump through its temporary string API:

```flang
comp build = comp fn() {
    register_df_handler("player:Sneak", on_sneak);
    register_df_handler("game:PlotStartup", on_startup);
}
```

The `player:` and `game:` prefixes choose the DiamondFire event block category. The compiler checks the sign name against the dump; the three older aliases `player_join`, `player_right_click`, and `plot_startup` still work. Player-event handlers may currently take one `DF_PLAYER` argument, while game-event handlers take none. These strings and `DF_PLAYER` are prototype interfaces. [The selected event design](design/072_DiamondFire_event_types.md) calls for standard-library zero-sized event types passed to handlers, with event operations such as cancellation provided by those types. The final build-context and player APIs remain open.
