# Only the owner can run a grant command

An exemption excuses a path, host, package or tool from a rule. Granting one is the
quickest way to make every other rule optional. So the grant commands
(`allow-write`, `allow-host`, `allow-package`, `approve-tool`) belong to the
owner. We stop an agent from running them in two independent ways:

1. **The CLI refuses.** It exits with an error when the environment says it was
   spawned inside an agent session. `guard install`
   and `guard uninstall` refuse in the same way.
2. **D2 denies the call.** D2 treats an agent running the guard's own CLI with
   a grant subcommand as self-modification ("channel 0"). It recognises the CLI
   however it is invoked: by name, through a package runner, or by path.

Each check covers a gap in the other. The CLI check reads environment
variables that the caller controls, and an older published version of the CLI
does not refuse the lifecycle commands. The D2 check runs in the hook, whichever
CLI version the agent reaches, but only for commands D2 recognises as the
guard's CLI. The
alternative, letting an agent request an exemption that the owner then
confirms, would put every grant through the channel the grant is meant to
bypass.

## Consequences

- An owner who works inside an agent session has to open their own terminal to
  grant an exemption. The remedy text in each denial says so.
- Any new verb that grants an exemption, or that changes whether the guard
  runs, needs both checks. `docs/agents/lessons.md` records how this was
  learned.
- Settings that work like an exemption but have no CLI verb, such as
  `d7_allowlist`, are edited by hand in `config.json`. A verb for them would be
  one more thing an agent could run on itself.
- D2 denies `cargo install` and `cargo uninstall` of the guard. It does not deny
  the same through npm, because npm does not hold the program that runs. A
  grant or lifecycle command through `npx`, `bunx` or `node …/bin.js` stays
  denied: the CLI it reaches may not refuse.

## Evidence

- `in_agent_session()` in `src/cli.rs`, `in_session()` in
  `src/harness/claude_code.rs` and `src/harness/cursor.rs`, and the test
  `every_command_that_changes_something_refuses_inside_an_agent_session()` in `tests/cli.rs`.
- `check()` in `src/detectors/d2/own_commands.rs`.
- `d7_allowlist` in `src/config.rs`.
- `src/detectors/d2/own_commands/tests.rs` and `src/hook/tests/self_protection.rs`.
