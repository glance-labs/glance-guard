# Modules

Glance guard is one package with a library and a binary. It is published to
crates.io as one crate, so a second workspace crate would have to be published
and versioned with it. Split one out only when something outside this
repository needs it.

## Where code goes

- **`src/main.rs`:** one line that calls `glance_guard::run()`. Logic goes in
  the library, where a unit test can reach it.
- **`src/lib.rs`:** the module list, and `pub use cli::run`. Every module is
  private, so nothing else becomes a promise to crates.io users.
- **Everything else:** one module per part of the guard in
  [docs/SPEC.md](../SPEC.md#architecture), named as the spec and `GLOSSARY.md`
  name it. Add a module with the code that needs it, never as a placeholder.

## Layout of a module

- **`foo.rs` is the module, and `foo/` holds its children:** never `foo/mod.rs`.
- **Split when a part has its own behavior to test:** `detectors.rs` declares
  `mod d2;`, and D2 lives in `detectors/d2.rs`. File length alone is no reason.
- **Open with a `//!` header:** what the module does, and what it must not do.
- **Children are private:** the parent declares them with `mod` and re-exports
  what callers need with `pub use`. Give an item the narrowest visibility its
  callers allow.

## The core is pure

The core and the detectors turn a `Call` into a `Verdict`. They read no clock
and no environment variable, and make no network request. Whoever calls them
passes the time, the home directory and the config in as values. A test then
builds the input and asserts on the verdict, with nothing to stub.

- **`Machine` holds what is read once:** the home directory, the environment,
  the time, and the hook's deadline (`answer_by`, `None` outside the hook).
- **Only the hook, `machine`, `Project` and `Network` read the monotonic
  clock:** the hook takes its deadline, `Machine::until` caps a step's own
  budget at it, and `machine::left` is the time left before a deadline.
  `Project` fixes D5's online deadline the first time D5 asks for it, and D5
  passes that value on. It also fixes the one for reading manifests, and tells D5
  when that has passed.
- **`Project` holds what is read on demand:** files, symlinks, git and the saved
  allowlists. It owns every cache over them. There is no trait for it: a test
  uses a temporary directory.
- **`Network` is the one trait:** the registry lookup and the judge's model
  call. Only D5 and the judge take it, so a signature shows who can go online.
- **`Case` is what a detector takes:** the call, the config and the `Project`,
  with the facts that several detectors share worked out once.
- **`shell` is text in, data out:** it opens no file and knows no path that
  matters. Types from the parser crates stay in `shell/tree`.
- **Only `harness` knows the harnesses:** each harness has a module under
  `src/harness/` and an entry in `HARNESSES`. No other module reads a harness's
  payload or writes its settings. Code that every harness shares stays in
  `harness.rs` or `install.rs`, never in one harness's module.

A `use` of `harness`, the judge's HTTP client or the CLI inside the core or a
detector is a review failure.

## Dependencies

The harness starts this binary on every tool call, so each crate costs start-up
time, binary size and audit. Use the standard library first. A new crate gets a
comment in `Cargo.toml` that says why, and an entry in
`THIRD_PARTY_NOTICES.md`. Turn off the default features you do not use.
