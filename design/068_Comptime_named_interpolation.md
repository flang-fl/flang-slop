# Question

Should a compile-time-known template select named fields from one statically typed runtime record, as in `interpolate("Hello %world, %thing", .{world: "World", thing: "Thingimajig"})`? Must every record field be used?

This is a named-record variant of the format question in [Question 060](060_Format_dependent_arguments.md). Its selected answer provisionally allows a compile-time value to shape runtime parameters; passing one inferred record is a simpler call shape that may coexist with that mechanism. The template, field names, and record type can be known at compile time even when field values are known only at runtime. Syntax below is provisional.

# Research

- [Zig language reference, *Compile-Time Parameters*](https://ziglang.org/documentation/master/#Compile-Time-Parameters): a `comptime` parameter requires a compile-time-known argument, while other parameters may hold runtime values.
- [Zig language reference, `@field`](https://ziglang.org/documentation/master/#field): a compile-time string can select a field from a value.
- [Zig `std.Io.Writer.print` implementation](https://github.com/ziglang/zig/blob/master/lib/std/Io/Writer.zig): `print` takes a `comptime` format and an inferred struct argument. Its parser resolves `{[name]}` against struct fields, reports a missing name at compile time, then reads the selected field for runtime formatting; it also rejects unused arguments. This is a particularly close precedent, though Zig's placeholder spelling and record literal syntax differ.
- [Rust formatting documentation, *Named parameters*](https://doc.rust-lang.org/std/fmt/#named-parameters): a format macro supports named placeholders and statically checks named arguments; its mechanism is a compiler macro rather than an ordinary function taking a record.
- [Question 055](055_Generic_type_model.md): selects inferred compile-time type parameters and explicit `comp` value parameters.
- [Question 060](060_Format_dependent_arguments.md): provisionally selects compile-time-generated runtime parameter specifications for formatting.

# Answers

## A. Compile-time named field selection from a record

Infer the record type from the supplied value. Require the template to be compile-time-known, parse each placeholder during compilation, check that the record has the named field and that its type supports the requested conversion, then generate runtime reads and appends. A runtime value in `world` is fine; only the template and field name need to be known early.

```flang
fn interpolate<#Fields: type>(comp template: str, fields: Fields) -> String {
    comp plan = parse_template(template)
    // Compile-time field checks and runtime output are sketched here.
    render(plan, fields)
}

let message = interpolate("Hello %world, %thing", .{
    world: world_from_input,
    thing: "Thingimajig",
})
```

The language still needs an operation to access a field by a compile-time string and inspect its type. The placeholder grammar and whether unused fields are errors remain open.

## B. Template-generated record type

Parse the template first and construct an expected record type or structural constraint with exactly the referenced fields. This may give contextual types to literals in the record, but requires dependent expected-type construction and a rule for extra fields. It fits the staged signature idea in [Question 060](060_Format_dependent_arguments.md).

## C. Dedicated interpolation syntax or macro

A macro or compiler intrinsic parses the template and generates ordinary field accesses. It can give precise diagnostics without general compile-time field reflection, but the facility would be specific to interpolation unless macros are available more broadly.

# Selected answer

Pending. The user has asked whether this model has precedent, but has not selected how flang should expose it or whether extra fields should be accepted.
