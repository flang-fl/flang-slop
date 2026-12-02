# Question

How should flang represent numbers too large (or too precise) for `DfNum` on DiamondFire, such as the currencies of an incremental game, and should ordinary `f32`/`f64` exist on the DiamondFire target at all?

Facts about the target, from Hypercube's `DecimalNumber` (the class behind every DF number):

- A DF number is a signed 64-bit integer counting thousandths: exactly 3 decimal places, largest value about 9.22 × 10^15.
- `a * b` computes `rawA * rawB / 1000` on the raw integers, so it silently wraps once |a·b| passes about 9.22 × 10^12, even when the true result would fit. `a / b` computes `rawA * 1000 / rawB`, so it wraps once |a| passes about 9.22 × 10^12.
- Addition and subtraction wrap silently past about 9.22 × 10^15.
- `Logarithm` computes in doubles and truncates to 3 decimals, so exact powers of the base can come out just below the whole number: `log(1000, 10)` is 2.999 and `log(10^12, 10)` is 11.999 (in-game self-test, 2026-12-02). Finding a number's power of ten therefore needs a correction step, such as comparing against `10^(e + 1)`.
- Available helpers: `Logarithm` (any base; returns 0 when undefined), `Exponent` (power), `Root`, `RoundNumber` (floor/ceil/nearest to a multiple), `MinNumber`, `MaxNumber`. Each is one Set Variable block.

- DF's `Bitwise` action has a *64-bit* mode that works on a number's raw `long` (`BitwiseAction`: `operand.rawValue()`, result `new DecimalNumber(value)`), and `+`, `-` and comparisons are exact on raw values. One DF number can therefore hold an IEEE bit pattern exactly, which makes D implementable. An experimental `df.F64`/`df.F32` (a SoftFloat port, `crates/flang/std/df_float.fl`) matches IEEE results bit for bit in a simulation of DF's number semantics (`scripts/float_check`); measured in game (2026-12-02, [plot-tests/README.md](../plot-tests/README.md)), an F64 add, multiply and divide take about 9.8, 11.6 and 23.8 µs, against 8.6, 7.0 and 7.1 µs for `Big` and 0.07 to 0.19 µs for `DfNum`; F64 comparison is about 2 µs.

An incremental game passes 10^15 quickly, and its multipliers multiply large values together.

# Research

- [Goldberg, *What Every Computer Scientist Should Know About Floating-Point Arithmetic* (ACM Computing Surveys, 1991)](https://doi.org/10.1145/103162.103163) — the mantissa/exponent model, rounding, and why adding a much smaller value to a large one is lost (absorption).
- [IEEE 754-2019, *Standard for Floating-Point Arithmetic*](https://doi.org/10.1109/IEEESTD.2019.8766229) — what `f32`/`f64` mean on every other target (binary formats, rounding modes, NaN, infinities, subnormals).
- [Berkeley SoftFloat (John Hauser)](http://www.jhauser.us/arithmetic/SoftFloat.html) — a reference software implementation of IEEE 754 on integer hardware; shows how much work bit-exact emulation takes (normalization, rounding, special cases per operation).
- [break_infinity.js](https://github.com/Patashu/break_infinity.js) and [break_eternity.js](https://github.com/Patashu/break_eternity.js) — the big-number libraries most web incremental games use: a mantissa in [1, 10) plus an exponent, trading precision for range and speed.
- [Swartzlander and Alexopoulos, *The Sign/Logarithm Number System* (IEEE Transactions on Computers, 1975)](https://doi.org/10.1109/T-C.1975.224172) — storing log(x): multiplication and division become addition and subtraction; addition needs a correction term log(1 + b^d).
- [Question 036](036_DiamondFire_native_types.md) — `DfNum` as a DiamondFire-native type; [Question 041](041_Runtime_integer_overflow_modes.md) — runtime overflow modes; [Question 064](064_Cross_target_semantics.md) — an ordinary operation means the same on every target, or is rejected at compile time.

# Answers

## A. A standard-library `Big`: `DfNum` mantissa in [1, 10) plus exponent

Written in flang itself, like break_infinity.js. With DF's 3 decimal places the mantissa keeps about 4 significant digits, which is enough to display `1.234e57`. Range is effectively unlimited (the exponent is a `DfNum`).

```flang
comp Big = struct {
    m: DfNum,   // 0, or 1 <= |m| < 10
    e: DfNum,
    fn mul(self: Self, o: Big) -> Big { normalize(self.m * o.m, self.e + o.e) }
    fn add(self: Self, o: Big) -> Big {
        // Shift the smaller operand by the exponent gap; a gap over 4 digits
        // leaves the larger one unchanged.
        ...
    }
    fn display(self: Self) -> DfString { "{self.m}e{self.e}" }
}

let coins = coins_of(p).mul(upgrade_multiplier(p));
```

## B. A standard-library `Big` with a whole-number mantissa in [10^5, 10^6)

The same idea with more precision: 6 significant digits. Two mantissas below 10^6 multiply to below 10^12, which stays inside DF's multiply limit. Costs a few more blocks per operation (dividing products back into range).

## C. A log-space number: store log10(x) in one `DfNum`

Multiplication is one addition block, powers are one multiplication. Addition needs `max + log10(1 + 10^(min - max))` (an `Exponent` and a `Logarithm` block). The 3 decimal places of the logarithm give a relative precision of about 0.23 % (2–3 significant digits), and zero and negative values need separate handling.

```flang
let income = log_coins_per_dive + log_multiplier;   // multiplication
```

## D. Emulate IEEE `f64` (or `f32`) exactly on DiamondFire

Ordinary `f64` would mean the same on DF as everywhere else (Question 064), implemented in software as SoftFloat does. Exact, but dozens of blocks per operation, and the range (about 10^308) is still finite.

## E. Reject `f32`/`f64` on DiamondFire

Per Question 064, a target may reject an unavailable operation. Programs use `DfNum` and one of A–C instead.

D or E (what ordinary floats do on DF) can combine with any of A–C (which big-number type the standard library offers).

Whether `Big` values can use `+`, `*` and `<` is [Question 084](084_Operator_overloading.md).

# Selected answer

B. The standard library provides a big-number type written in flang, with a whole-number `DfNum` mantissa kept in [10^5, 10^6) (6 significant digits) and a `DfNum` exponent. What ordinary runtime `f32`/`f64` do on DiamondFire (D or E) is deferred; the motivating game only needs the big-number type.
