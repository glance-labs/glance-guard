# Fixtures

The answers that the guard has to give to a fixed set of calls, and samples that
tests read. The commands are test data: the guard reads them and
nothing runs them. Every value that looks like a secret is made up.

| Folder | Holds | Read by |
|---|---|---|
| `decisions/` | Calls the hook can replay from start to end | `tests/decisions.rs`, `tests/timings.rs` (C1), and D6a's tests |
| `shell/` | What the two shell readers have to return for each recorded command under 8,000 characters. `left` is what remained of the parse budget, and `/repo` was the working directory. | `src/shell/` |
| `d7/` | Sample READMEs for D7, hostile and ordinary | `src/detectors/d7/` |
| `tls/` | A made-up certificate for `judge.invalid` and its key, as hex. The local HTTPS server in a test uses them, and nothing trusts them. | `src/network/` |

## `decisions/`

One file per suite, and one case per line. `{ROOT}` stands for the directory the
replay runs in.

`worlds` maps a name to the files a case starts from, by path. A string is a
file's content, `null` is an empty directory, and `link` is a symlink's target. A
long text is `{"$text": […]}`: plain parts, and `[text, times]` for a repeat.

| Key | Holds |
|---|---|
| `id` | The check's name in the suite. Corpus, crasher and self-security cases open with the ID the ADRs cite, such as `A35`. |
| `world` | Which world the case starts from |
| `home`, `glance_home` | `HOME`, and the directory the replay links `~/.glance` to. Default: `{ROOT}/home` and `{ROOT}/glance`. |
| `env` | Environment variables to add |
| `config` | Keys to set in `config.json`. The judge and the registry lookup are always off. |
| `owner_turns`, `turns_since` | The owner's messages, and how many messages came after the last one |
| `call` | The harness's payload |
| `expect` | The whole verdict: the decision, its source, and the reason unless it is an `allow` |
| `todo` | Optional. A known gap in SPEC, such as `FR-15`: `expect` holds the right answer, the replay skips the case while it differs, and fails once it matches |

The guard cuts the text it quotes from a call to a length. Where the cut falls
inside the directory's path, the fixture holds `…` for the quote. With the judge
off, a consequential call that no detector stops is an `allow` from `judge`.
