# Question

Which files may write `impl Trait for Type`?

[Question 089](089_Where_type_trait_implementations_live.md) allows a separate `impl Trait for Type { ... }` block for a type defined elsewhere, and left open who may write one. The MVP allows any file. If two files implement the same trait for the same type, the program has two meanings for `a + b`. Today that is a compile error when both are loaded, so adding an import can break a program that compiled before. Restricting implementations to the trait's or the type's own file ("coherence") rules this out, but then a game cannot, for example, give the std's `df.Big` its own `Currency` trait from a third-party library.

# Research

- [Rust RFC 1023: rebalancing coherence](https://rust-lang.github.io/rfcs/1023-rebalancing-coherence.html) and [RFC 2451: re-rebalancing coherence](https://rust-lang.github.io/rfcs/2451-re-rebalancing-coherence.html) — the orphan rule: an `impl` must be in the crate of the trait or of the type; the cost (needing "newtype" wrappers) and how it was relaxed.
- [GHC User's Guide: orphan instances (`-Worphans`)](https://downloads.haskell.org/ghc/latest/docs/users_guide/using-warnings.html#ghc-flag-Worphans) — Haskell allows instances anywhere and warns about ones in neither module.
- [Swift SE-0364: warning for retroactive conformances of external types](https://github.com/swiftlang/swift-evolution/blob/main/proposals/0364-retroactive-conformance-warning.md) — Swift allows them, and warns because two modules may conform the same type differently.
- [Oliveira, Moors, Odersky: *Type classes as objects and implicits* (OOPSLA 2010)](https://dl.acm.org/doi/10.1145/1869459.1869489) — Scala: instances are scoped values, so different parts of a program may use different instances.
- [Question 025](025_Platform_interface_conformance.md) — files declare the traits they implement; [Question 033](033_Member_origin_qualification.md) — qualification.

# Answers

## A. Orphan rule: only the trait's file or the type's file

Every `(Trait, Type)` pair has one possible home, so two imports can never conflict. A game wraps a foreign type in its own struct to give it a foreign trait.

```flang
// in game.fl: allowed, because `Currency` is declared here
impl Currency for df.Big { ... }
// in game.fl: rejected, both `df.Mul` and `DfNum` are std's
impl df.Mul(df.Big) for DfNum { ... }
```

## B. Anywhere, but at most one per program

Any file may implement; two implementations of the same pair anywhere in the program are an error (as now). Flexible, but the error can appear only when two libraries meet.

## C. Anywhere, with a warning outside the trait's or type's file (Haskell, Swift)

As B, plus a warning on "orphan" implementations, to make the risk visible.

## D. Scoped implementations

An `impl` outside the trait's and type's files applies only where it is imported or in scope; different files may use different implementations. Most flexible; `a + b` may then mean different things in different files.

# Selected answer

**A.** An implementation of a trait for a type must be written in the file that declares the trait or the file that declares the type (an orphan rule), so two imports can never supply conflicting implementations. To give a foreign type a foreign trait, a program wraps the type in its own struct.

Qualification (asked while implementing): the file that declares a type used as one of the trait's arguments may also write the implementation, as in Rust's [RFC 2451](https://rust-lang.github.io/rfcs/2451-re-rebalancing-coherence.html). A game file declaring `V2` may write `impl df.Mul(V2) for DfNum { ... }`, so that `2 * v` works ([Question 090](090_Mixed_operand_operators.md)). Each combination of trait, arguments and implementing type still has only these homes. Whether "file" later widens to a package remains open.
