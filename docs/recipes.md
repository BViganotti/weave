# Recipe reference

Recipes are pure data, not closures. They cannot perform I/O, read time or
capture mutable state. That is what makes cache keys, traces and portability
sound.

## Read plans

Every evaluation first computes a **read plan** from the recipe and its declared
input values.

| Strategy | Recipes | Reads |
|---|---|---|
| none | `const` | no inputs; value supplied by transaction |
| all | arithmetic, comparison, string, list, aggregation | every declared input |
| select | `select` | the condition and exactly one branch |
| and | `and` | left; right only when left is true |
| or | `or` | left; right only when left is false |

Unread inputs are not observed dependencies. An unset input is an error only if
the read plan needs it. This is why a `select` can commit while its latent branch
is not computed.

## Arithmetic

| Recipe | Inputs | Result |
|---|---|---|
| `add`, `sub`, `mul` | 1..128 numbers | int if all ints (checked), float if mixed |
| `div` | 2 numbers | finite float; zero divisor is an error |
| `rem` | 2 ints | checked integer remainder |
| `neg` | 1 number | checked negation |
| `abs` | 1 number | checked absolute value |
| `min`, `max` | 1..128 numbers, or one list | chosen original typed value |
| `sum` | 1..128 numbers, or one list | int while all ints; float after mixing |
| `clamp` | value, min, max | value or a bound; min ≤ max required |

Integer overflow is an error, never a wrap. Floating results must be finite.
Mixed int/float comparisons go through f64; prefer same-typed data when exact
64-bit integer comparisons matter.

## Comparison and booleans

| Recipe | Inputs | Notes |
|---|---|---|
| `eq`, `ne` | 2 values | type-strict, including float bits |
| `lt`, `le`, `gt`, `ge` | 2 numbers, strings, bools or blobs | same type or numeric mix |
| `and`, `or` | 2 bools | short-circuit; the right input is latent when skipped |
| `not` | 1 bool | |
| `select` | condition, then, else | condition bool; one branch read |
| `any`, `all` | 1..128 values, or one list | truthiness; empty list: any=false, all=true |

Truthiness: nonzero number, true, non-empty string/blob/list. The boolean
recipes themselves require booleans; truthiness is used by `any`, `all` and
queries.

## Strings, blobs, lists

| Recipe | Inputs | Result |
|---|---|---|
| `concat` | 1..128 strings | string, bounded by 1 MiB |
| `len` | string/blob/list | number of characters, bytes or items |
| `slice` | value, start, end | clamped character/item slice; end exclusive |
| `upper`, `lower` | string | Unicode-aware case mapping |
| `list` | 0..128 values | list of read values |
| `index` | list/string, index | item or one-character string |
| `count` | 1..128 values, or one list | number of values/items |

String operations count Unicode scalar values, not bytes. `slice` clamps the
range to the value length; a reversed range returns empty. Negative indices are
errors. Blob values are first-class but the built-in recipes only measure them;
blobs are supported directly through the library and API.

## Errors

A recipe error has category `eval`, the node id and a message naming the recipe.
Examples: division by zero, integer overflow, wrong operand type, a selected
branch without a value, an out-of-range index, or a non-finite float result.
Recipe errors abort the entire transaction.

## Extending recipes

v1 intentionally has no user-defined closures. Adding a recipe is a data-model
change: update the enum, arity, read strategy, executor, trace/cache naming and
tests. Cache format strings include the recipe name, and bumping the format
version invalidates old entries safely. No migration is needed because cache
entries are disposable.
