# Question

How does a program choose whether a function call is expanded at the call site or remains a call?

On DiamondFire, every non-expanded function becomes its own code line (a separate template the player places), and each call costs a Call Function block and a chest of at most 27 arguments. Small wrappers such as `player.send` would be wasteful as separate functions. Large shared helpers are wasteful when duplicated, because code lines have limited length. Syntax below is provisional.

# Research

- [Zig language reference: `inline fn`](https://ziglang.org/documentation/master/#inline-fn) — `inline fn` guarantees that every call is expanded at compile time, which also propagates compile-time-known arguments into the body.
- [Rust Reference: the `inline` attribute](https://doc.rust-lang.org/reference/attributes/codegen.html#the-inline-attribute) — `#[inline]` is only a hint; the compiler decides.
- [Kotlin: inline functions](https://kotlinlang.org/docs/inline-functions.html) — `inline` copies the function and its lambda arguments into the call site, motivated by call overhead.
- [Question 061](061_Optional_compile_time_specialization.md) — specialization on compile-time-known arguments is already selected; inlining is a separate decision about code placement.

# Answers

## A. A declaration keyword that guarantees expansion

`inline fn send(...) { ... }` is always expanded; other functions are always calls. Predictable, and visible where the function is written.

## B. A call-site choice

`@inline(f(x))` or similar expands one call. The caller decides, at the cost of noise at every site.

## C. Compiler policy without source markers

The compiler decides from size, recursion, and target limits such as DF line length. Least noise, but generated template count becomes hard to predict.

# Selected answer

Pending. The MVP compiler implements A provisionally: `inline fn` always expands (and may not use `return` yet); other runtime functions become DiamondFire functions, specialized per set of `comp` arguments.
