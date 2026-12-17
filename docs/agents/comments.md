# Comments

A comment says why. It stays short. It earns every line.

The default ceiling is 3 lines per block. A public item keeps a one-line
summary, so an IDE hover still says what the item is. A Rust `//!` module header
is exempt: it documents the module. A `///` item doc is not exempt.

Code comments are not audit logs or decision logs.

## Decide in this order

1. Delete a block that restates what the code does.
2. Delete a sentence that narrates how the code came to be. The pull request
   description holds that history.
3. Keep a remaining why in at most 3 lines, in the present tense.
4. Keep a bare issue or ADR number only when the code is not understandable
   without opening it. When the sentence already states the fact, drop the
   number.
5. Keep the one-line summary on a public item.

Stop when you do not understand the comment. Leave it alone.

A remaining why may run past 3 lines in four cases:

- The implementation is weird, and the comment is what makes it defensible.
- The block is a `ponytail:` marker.
- The block names a bound that looks arbitrary.
- The block names a rejected alternative a reader would otherwise try again.

If a comment exists because the code is unclear, fix the code in a different
pull request. A comment edit stays comment-only.

## What earns the words

From `src/cli.rs`, a constraint the code cannot show:

```rust
// Not 2: Claude Code reads a hook's exit 2 as a block.
const FAILED: u8 = 1;
```

Without that line, the next reader is free to change 1 to the usual 2 for a
usage error.

A comment that stops the next reader putting a bug back earns its place the same
way. Say what must not happen, and why. Leave out how the bug was found.

## `ponytail:` comments

A deliberate shortcut with a known limit names the limit, its cost, and what
would change it:

```rust
/// ponytail: reads the whole transcript on every call. Fine to a few megabytes;
/// seek from the end if a long session shows up in the timing tests.
```

Without all three it is a shortcut nobody can price.

## The lint

The `comment-block-ceiling` hook in `.pre-commit-config.yaml` rejects a run of
more than 20 `//`, `///` or `#` lines in Rust, shell and YAML. A green lint does
not mean a block meets the 3-line bar.
