# Question

What happens when a build registers more than one handler for the same DiamondFire event?

DiamondFire runs one code line per event block. [Question 072](072_DiamondFire_event_types.md) selects registration by the handler's event type, so two libraries or modules may each register a `df.Join` handler.

# Research

- [Hypercube `EventExecutor`](https://github.com/MCDiamondFire/diamondfire/blob/159203552e55911f220d7a838add0542b3a89554/hypercube.core/src/main/java/com/mcdiamondfire/code/executor/reader/EventExecutor.java) — an event is executed through a single instruction reader for its line.
- [Question 065](065_Program_entrypoints.md) — the build entry registers runtime entries; it does not yet say whether registrations compose.

# Answers

## A. Reject duplicates

A second handler for the same event is a compile-time error. Simple, but composing libraries requires a manual combined handler.

## B. Concatenate in registration order

All handlers for one event run in one line, in registration order. Libraries compose, but an early `return` (DF `End`) in one handler also stops the handlers after it.

## C. Each handler becomes a function called from the event line

The event line calls each handler's function in order, so a `return` in one handler only ends that handler. This costs one extra template and Call Function block per handler.

# Selected answer

Pending. The MVP compiler implements B provisionally.
