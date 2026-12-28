# Where tests go

Rust has two kinds of test. Pick the kind first, then the file.

## Integration tests

**`tests/<name>.rs`:** when the test runs the built binary. Cargo builds each
file as its own crate, and only these tests get `CARGO_BIN_EXE_glance-guard`.
They check what a caller sees: exit status, stdout, stderr and the files under
`~/.glance`. Example: `tests/cli.rs`.

Give every run its own scratch home: set `HOME`, and `USERPROFILE` for Windows.
The guard keeps its state in `~/.glance` and reads no variable that moves it, so
a test without its own home reads and writes the developer's. Set the home even
for a test of `--state-dir`: the guard reads `~/.claude` as well. A unit test
passes a scratch home to `Machine::new` instead.

## Tests that run apart

`cargo test` skips these, and each file's header has its command:

- **`tests/timings.rs`:** commands that must not outlast the harness. CI runs
  it.
- **`tests/fuzz.rs`:** generated input for the hook. CI runs it.
- **`src/judge/tests/live.rs`:** asks a real model. Run it by hand before a
  release and after any change to the judge's prompt.

## Unit tests

Every other test is a unit test. It compiles inside the crate under
`#[cfg(test)]` and lives in the deepest module whose behavior it checks.

- **`foo/tests.rs`:** when the test checks one module, `foo`. `foo.rs` ends with
  `#[cfg(test)] mod tests;`.
- **The parent's `tests.rs`:** when the test checks how sibling modules work
  together, or the parent's own items. Tests on one topic go in
  `<parent>/tests/<topic>.rs`, declared in `tests.rs` as `mod <topic>;`.

When both fit, use the parent's tests. Do not write an inline
`mod tests { … }`.

### Imports

- `foo/tests.rs` and a topic file open with `use super::*;`, which reaches their
  parent's private items.
- `foo/tests.rs` reaches the parent's shared fixtures with
  `use crate::<path>::<parent>::tests::*;`.

### Helpers

- A helper with one user lives in that user's file.
- A helper several modules use lives in the parent's `tests.rs` at `pub(super)`.
- A production item stays as narrow as its callers allow. Never widen one for a
  test.

## Fixture files

Files a test reads go in a directory named `fixtures/`, such as
`tests/fixtures/`. Their bytes are the test: `.gitattributes` and the pre-commit
hooks leave them alone, and so does every edit that is not about the test.
Clean a command taken from real use first, as [scope.md](scope.md) says.

### Recorded answers

`tests/fixtures/decisions/` and `tests/fixtures/shell/` hold the answers that the
guard has to give to a fixed set of calls and commands.
[Their README](../../tests/fixtures/README.md) has the format.

- **The data does not change to fit the code:** an intended difference
  needs the maintainer's approval and a line in the ADR that covers it.
- **Each test that reads the data asserts how many cases there are:** never lower
  that number.

## What a test says

- **Name it for the behavior, as a sentence:**
  `an_unknown_argument_fails_without_blocking_the_harness`, not `test_args`.
- **Keep a test's ID in its name or data:** the corpus, crasher and
  self-security IDs (`A`, `B`, `C`, `S`) are how the ADRs refer to a test.
- **A bug fix comes with the test that failed before it.**
- **Assert the whole verdict:** the decision, the detector and the reason. A
  test that checks only "not allowed" passes when the wrong detector fires.
- **A known false positive is a todo test:** name it `todo_…`, assert the right
  answer, and mark it `#[should_panic(expected = "false positive")]`, with
  `false positive` in the assertion's message. The suite passes while the bug
  stands. Once it is fixed, the test fails with "did not panic": then remove the
  attribute and the `todo_` prefix.
- **Any other known gap in SPEC is a todo test too:** a miss or a misreading.
  It works the same way, with `expected = "known gap"` and the gap named in the
  message: `known gap (FR-15): …`. Never assert the wrong answer instead. A
  recorded case marks a gap with `todo`, as
  [the README](../../tests/fixtures/README.md) says.
- **Never assert how long something took:** a busy machine fails it. Timing
  tests are separate.
