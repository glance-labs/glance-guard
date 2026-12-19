# A write to a git hook asks

Writing a file under `.git/hooks`, a submodule's `.git/modules/<name>/hooks`
or `.husky` is arbitrary-code persistence. The hook runs on the owner's next
commit, with their shell and credentials, and the agent's session never shows
it. That alone would justify a deny. Agents also scaffold husky hooks when
asked, though, and both the attack and the legitimate use are rare. A prompt
costs little, and a block would land on real work. We decided that a write or
delete there asks. How often the rule fires sets the tier, not how bad the
attack is.

## Consequences

- Deleting a git hook, or a script under a project's `hooks/`, asks for the
  mirror reason. A delete weakens safety but grants the agent nothing, so a
  deny would stop a developer removing their own build hook. A hook script in
  an agent's dot folder is different: a write or a delete denies (ADR-0027).
- A project-root `hooks/` directory is not an agent control surface. Still,
  `core.hooksPath` can point git at it, so a file there gets the same ask if
  git could run it: no extension, or `.sh`, `.py`, `.js`, `.mjs` or `.cjs`. A
  React hook such as `hooks/useAuth.ts` does not ask. The reason for
  the ask names the root `hooks/` directory rather than `.git/hooks`.

## Evidence

- `Surface` in `src/surface.rs`, and `is_hook_script()` there.
- Cases S5h5 to S5h7 in `src/core/tests/agent_files.rs`.
