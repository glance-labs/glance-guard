# Scope

This repo holds the guard: detectors, judge, CLI and hook adapter. It is Apache 2.0
licensed.

## Written for public readers

Treat everything here as public: files, commit messages, issues, pull requests
and their comments. Git history keeps what a later commit deletes.

- **Self-contained text:** a reader who has only this repo can follow it. State
  the point instead of linking to something they cannot open.
- **No personal information:** no private names, email addresses, home paths or
  session transcripts. A command taken from real use is cleaned before it
  becomes a test.
- **Nothing undisclosed:** no internal plans, private repositories or private
  conversations.
- **Known gaps are stated:** the spec and the ADRs say where the guard falls
  short, with examples. A newly found way past the guard is reported as
  [SECURITY.md](../../SECURITY.md) describes, and the maintainers decide whether
  it stays private.

## Self-contained code

The guard depends on no other Glance package. Keep it that way.
