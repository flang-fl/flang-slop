# Question

How should a flang `Player` value on DiamondFire identify its player and perform player actions?

The current compiler has a provisional `DF_PLAYER` capability that means the event's current selected player. The user wants a `Player` or `DfPlayer` implemented in the DiamondFire standard library as a wrapper around a `DfString` containing the player's UUID. A method would select that UUID, perform its action, then reset the selection. The compiler can optimize redundant selection operations later. Names and syntax below are provisional.

```flang
comp Player = struct { uuid: DfString }

fn send_message(self: Player, message: DfString) {
    #dfir select_object "PlayerName" args(self.uuid);
    #dfir player_action "SendMessage" args(message) tags(..default);
    #dfir select_object "Reset";
}
```

# Research

- [Terracotta's DiamondFire action dump](https://github.com/Owlfroggy/terracotta/blob/c2886431f0fb69362c6e3fa48d64cb4d0bfd05ea/src/data/actiondump.json) — lists Select Object `PlayerName` with a text argument described as a name or UUID, and `Reset` as deactivating the selection. These are the target operations that motivate the wrapper. The dump does not settle how flang should handle nested selections.
- [Terracotta's block serializer](https://github.com/Owlfroggy/terracotta/blob/c2886431f0fb69362c6e3fa48d64cb4d0bfd05ea/src/compiler/codeBlock.ts) — represents selection and action blocks as distinct code blocks with target and argument information, supporting optimization at a block IR level.
- [Question 036](036_DiamondFire_native_types.md) — DiamondFire-native types, including a provisional `DfString`, exist alongside ordinary flang types.
- [Question 062](062_External_capabilities.md) — ordinary external output authority must flow explicitly; a player value can serve as the capability for actions addressed to that player.
- [Question 069](069_DiamondFire_low_level_IR.md) — selects a low-level DF IR that the standard-library wrapper can produce.

# Answers

## A. Make player selection an implicit compiler state

`Player` is a compiler-recognized value tied to DiamondFire's current selection. Methods become special compiler operations. This can avoid repeated selections, but makes player behavior depend on backend magic and constrains ordinary storage and passing of player identities.

## B. Store a UUID in a standard-library wrapper and use selection around actions

`Player` or `DfPlayer` is implemented in the DiamondFire standard library and wraps a `DfString` UUID. Its methods lower through DF IR to select the player, perform the action, and reset selection. The optimizer may remove or combine redundant Select Object operations while preserving behavior.

## C. Add a native player value distinct from UUID strings

The compiler and DF backend provide a special player primitive with dedicated method lowering. This may hide selection costs but makes representation and interoperation with ordinary DF strings compiler-defined.

# Selected answer

**B, with qualification:** A DiamondFire player wrapper will live in the DF standard library, contain a `DfString` UUID, and implement actions by selecting that player, emitting the action, then resetting selection. DF IR will expose those low-level operations so an optimizer can reduce redundant selections. `Player` versus `DfPlayer`, the exact UUID and `DfString` APIs, behavior under nested selections and early exits, and the precise reset rule remain open. The current `DF_PLAYER` compiler type is a prototype placeholder, not the final representation.
