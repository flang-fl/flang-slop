# Question

On DiamondFire, what does a runtime enum value store, so that saved values survive reordering the options?

Asked 2026-12-03 for upgrade ids. You want:
- a closed set of ids with exhaustive `match`;
- a stable stored value, not a number from the options' order, so adding or reordering upgrades doesn't change what old saves mean.

```flang
comp UpgradeId = enum DfString {
    Helmet = "helmet";
    Fins = "fins";
    Tank = "tank";
}

comp Owned = df.PerPlayer(UpgradeId) { name = "last_bought", saved = true };
match id {                       // exhaustive: a missing option is an error
    .Helmet => ..., .Fins => ..., .Tank => ...,
}
```

**What is already decided:**
- **Representation** ([Question 045](045_Enums_and_tagged_unions.md)): an `enum T` is a closed set of named compile-time `T` values, and a runtime enum value stores only an option identifier, the smallest unsigned integer that distinguishes the options.
- **Duplicates** ([Question 046](046_Duplicate_enum_values.md)): two options may share an associated value.
- **Associated values** ([Question 047](047_Enum_associated_value_access.md)): a runtime enum value can yield its associated value through generated, option-dependent code.
- **Reverse lookup** ([Question 048](048_Enum_reverse_lookup.md)): there is no built-in conversion from a `T` value back to an enum.

Under Question 045, the identifier is the option's position, so reordering changes stored values. That is your concern. DiamondFire has no small integers, so the identifier would be a number variable anyway. The compiler does not implement `enum` yet.

# Research

- [Question 045](045_Enums_and_tagged_unions.md), [046](046_Duplicate_enum_values.md), [047](047_Enum_associated_value_access.md), [048](048_Enum_reverse_lookup.md), [049](049_Union_tag_representation.md) (union tags).
- [TypeScript handbook: string enums](https://www.typescriptlang.org/docs/handbook/enums.html#string-enums) — each member is initialised with a string, which is its runtime value. Readable and stable when members are reordered, but values must be unique.
- [Rust reference: discriminants](https://doc.rust-lang.org/reference/items/enumerations.html#explicit-discriminants) — explicit discriminants (`A = 3`) pin a variant's stored number independent of order, and must be unique.
- [Protocol Buffers: enums](https://protobuf.dev/programming-guides/proto3/#enum) — field numbers are written explicitly and never reused, so schemas evolve without breaking stored data. This is the discipline that order-independent ids buy.
- [Swift: raw values](https://docs.swift.org/swift-book/documentation/the-swift-programming-language/enumerations/#Raw-Values) — `enum UpgradeId: String` stores cases with unique raw values, and `init?(rawValue:)` converts back.

# Answers

## A. The associated value is the stored value (DiamondFire, when `T` has a runtime form)

An `enum DfString` value is stored as its string, and an `enum DfNum` as its number. So `"tank"` is what the variable holds, readable in DF and stable when the options are reordered.
- **Unique values:** for these enums the values must be distinct, a compile-time error otherwise. This narrows Question 046.
- **Matching** compares against the strings.
- **Raw conversion:** converting a raw `DfString` back is a checked `UpgradeId.from(text) -> Option(UpgradeId)`, a search over the options. Question 048 already allows that as library code.

```flang
let id: UpgradeId = .Tank;          // stored as "tank"
p.send("{id.value()}");             // "tank"
```

This qualifies Question 045 for DiamondFire. Native targets keep compact identifiers.

## B. Identifiers come from option names, not positions

The stored identifier is the option's *name* as text (`"Tank"`) on every target, so reordering changes nothing. Renaming an option does change stored data. Associated values stay separate and may repeat (Question 046 unchanged).

```flang
comp UpgradeId = enum DfString { Helmet = "Diving Helmet"; Tank = "Air Tank"; }
// stored: "Helmet", "Tank"; .value() gives the display names
```

## C. Numbers, with explicit pinned identifiers allowed

Keep numeric identifiers (Question 045), but let an option pin its number (`Tank = "tank" @ 3`, spelling illustrative). Pinned numbers must be unique, and unpinned enums number by position. Stable only if you pin, and the stored data is opaque.

# Selected answer

**A.** On DiamondFire, an enum whose value type has a runtime form (`DfString`, `DfNum`) stores its associated value: an `enum DfString` value is held as its string. Such an enum's values must be distinct. Chosen 2026-12-03.

Qualification (from the user's note): no manual conversion is needed for saving. A stored enum variable holds the value itself, and reading it gives the enum back, so reordering options never changes saved data. `T.from(value) -> Option(T)` checks a raw value (text from a command, or an old save). A saved value whose option was later removed matches no option, so programs that remove options migrate old values through `from`.

Follow-up, 2026-12-03: because an `enum DfString` value is its text, such an enum can key a dictionary, `DfDict(UpgradeId, DfNum)`. The entries are stored under the option's text (`"tank"`), and `keys()` gives back enum values.
