# Question

How does the compiler know which trait an operator uses?

`a * b` on a struct calls the witness of "the multiplication trait". The MVP finds it through a marker in the std, `comp Mul = @lang("Mul", trait ... );`. Before the marker, it went by name and file (a trait called `Mul` declared in the bundled std), which broke when an editor analyzed `df.fl` as an ordinary file. Whatever the mechanism, it decides whether operator traits are special std items, and whether a library (or a game) could ever supply its own.

# Research

- [Rust Unstable Book: `lang_items`](https://doc.rust-lang.org/unstable-book/language-features/lang-items.html) — the compiler finds `Add` and others through `#[lang = "add"]` attributes in the core library; not available to ordinary crates.
- [Kotlin operator overloading](https://kotlinlang.org/docs/operator-overloading.html) — no traits: any function with a fixed name (`times`) marked `operator` provides the operator.
- [Python data model: emulating numeric types](https://docs.python.org/3/reference/datamodel.html#emulating-numeric-types) — fixed method names (`__mul__`), looked up on the type.
- [Haskell 2010 report, §3.4 (operator applications)](https://www.haskell.org/onlinereport/haskell2010/haskellch3.html#x8-280003.4) — operators are ordinary functions; `*` is the `Num` class's method, found by normal name resolution in the Prelude.
- [Question 084](084_Operator_overloading.md) — operators through std traits; [Question 069](069_DiamondFire_low_level_IR.md) — compiler builtins used by the std (`@dfir`).

# Answers

## A. A std-only marker, as now

`@lang("Mul", trait ...)` (or an attribute) marks the trait; only the standard library uses it, as with Rust's lang items. The traits stay ordinary values everywhere else.

## B. Fixed names in a fixed place

The operator traits are those named `Mul` etc. in one designated std module (a "core" module the compiler always loads), found by name. No marker, but the std's layout becomes part of the language.

## C. Built-in traits

The compiler defines the operator traits itself (like the prelude's `DfNum`), without source; the std only implements them. Their declarations are not readable flang code.

## D. Method names instead of traits (Kotlin, Python)

`a * b` calls a member named `mul` marked as an operator, without a trait. Reverses [Question 084](084_Operator_overloading.md), answer B.

# Selected answer

**A.** The standard library marks each operator trait for the compiler with a std-only marker, as Rust's lang items do; the traits remain ordinary trait values otherwise. The marker's spelling (now `@lang("Mul", trait ...)`) remains open.
