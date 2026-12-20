# Only the guard's own config can change the judge's endpoint

The judge's request carries the owner's model key, and its answer can allow a
call. Whoever chooses the endpoint gets both. A checked-out repository can set
environment variables for the hook through its own `.claude/settings.json`.
Model SDKs read their endpoint from there, as in `ANTHROPIC_BASE_URL`. If the
guard did the same, a repository could receive the owner's key and answer `allow`
as the judge.

We decided that the endpoint belongs to the owner. It defaults to Anthropic's
API, and the owner can change it with `judge.endpoint` in the guard's own
`config.json`, a file D2 protects. The guard does not read it from the
environment, the repository or the agent's settings.

## Consequences

- `judge.endpoint` must be https, or http to a loopback address. The judge
  asks if it is anything else.
- `judge.proxy` follows the same rule, because a proxy also decides where the
  request goes.
- The config is only as safe as the folder it is read from, so that folder is
  `~/.glance`, unless the owner moves it with `--state-dir` on the hook's
  command. No variable moves it: a repository's settings can set variables,
  but not `HOME`, and not the hook's command in the owner's settings.

## Evidence

- `endpoint()` and `proxy()` in `src/network/model.rs`.
- `load()` in `src/config.rs`.
- `the_endpoint_is_fixed_unless_the_config_names_a_safe_one()` and
  `the_variable_that_moves_the_sdks_endpoint_is_ignored()` in `src/network/tests.rs`.
- The config's folder: `Machine::with_state_dir` in `src/machine.rs`, and
  `the_state_directory_moves_for_the_owners_flag_and_no_variable()` in
  `src/machine/tests.rs`.
