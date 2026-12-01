# Deferred prototype changes

This file tracks concrete prototype cleanup without turning it into an agreed language design or the next implementation priority.

## DiamondFire game-value expression

The current `#dfir game_value "UUID" args()` inherits the `args()` shape used by DF actions. A game-value item has no action arguments or tags, so the suffix is misleading. A game value can have a target selection, which a future source form must represent. Revisit this alongside [Question 075](design/075_DiamondFire_game_values.md) and the eventual event/player standard-library API; keep the current form working until its replacement is designed. **Priority: deferred.**
