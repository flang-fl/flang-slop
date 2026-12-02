# Question

How does a trait declare type parameters, and how does it name a type that the implementation chooses (such as an operator's result type)?

The MVP std declares `comp Mul = trait(Rhs: type = Self, Out: type = Self) { fn mul(self: Self, other: Rhs) -> Out; };`. `Rhs` is chosen by the user of the trait ([Question 090](090_Mixed_operand_operators.md): `impl Mul(DfNum)`). `Out` exists only so `2 * big` can return a `Big` from an implementation on `DfNum` (`impl Mul(Big, Big) for DfNum`). But `Out` is not really a choice for the user: for given `Self` and `Rhs` there is one result type, and today nothing stops two implementations differing only in `Out`. Syntax below is provisional.

# Research

- [Rust Reference: associated types](https://doc.rust-lang.org/reference/items/associated-items.html#associated-types) and [RFC 195 (associated items)](https://rust-lang.github.io/rfcs/0195-associated-items.html) — `trait Mul<Rhs = Self> { type Output; ... }`: the right operand is a parameter (an input), the result an associated type (an output fixed by the implementation).
- [Chakravarty, Keller, Peyton Jones: *Associated type synonyms* (ICFP 2005)](https://www.microsoft.com/en-us/research/publication/associated-type-synonyms/) — types defined per instance, inside the class.
- [Jones: *Type classes with functional dependencies* (ESOP 2000)](https://web.cecs.pdx.edu/~mpj/pubs/fundeps.html) — the alternative: all types are parameters, and a declared dependency (`Self, Rhs -> Out`) says some are determined by others.
- [.NET `IMultiplyOperators<TSelf, TOther, TResult>`](https://learn.microsoft.com/en-us/dotnet/api/system.numerics.imultiplyoperators-3) — all three as parameters, as flang has now.
- [Swift: associated types](https://docs.swift.org/swift-book/documentation/the-swift-programming-language/generics/#Associated-Types) — `associatedtype` in protocols.
- [Question 055](055_Generic_type_model.md) — explicitly supplied compile-time parameters are written in `()`; inferred ones in `<>`.

# Answers

## A. Parameters in `()`, results as associated types (Rust)

The trait lists what the user chooses as parameters, and declares what the implementation fixes as a member type. One `Out` per `Self` and `Rhs`, guaranteed.

```flang
comp Mul = trait(Rhs: type = Self) {
    comp Out: type;
    fn mul(self: Self, other: Rhs) -> Out;
};
impl df.Mul(Big) for DfNum {
    comp Out = Big;
    inline fn mul(self: DfNum, other: Big) -> Big { big(self) * other }
}
```

## B. All parameters in `()`, as now

`trait(Rhs: type = Self, Out: type = Self)`; an implementation writes every argument that differs from its default (`impl Mul(Big, Big) for DfNum`). Simple and uniform, but `Out` is not fixed by `Self` and `Rhs`.

## C. As B, with the result inferred from the witness

Parameters as now, but an argument such as `Out` may be left out of the `impl` header and is taken from the witness's signature (`fn mul(...) -> Big`). Shorter `impl` headers, still no uniqueness guarantee.

## D. No result parameter: an operator returns `Self`

Drop `Out`. `2 * big` then cannot be implemented on `DfNum` (it would have to return a `DfNum`); mixed operands work only with the user type on the left.

# Selected answer

**A.** A trait's type parameters are the types its users choose (an operator's right operand); a type the implementation fixes, such as an operator's result, is an associated type declared in the trait and defined in each implementation. For a given implementing type and set of parameters there is exactly one associated type. The declaration and definition syntax remains open.
