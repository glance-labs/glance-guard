# Picking work

Issues for this repo sit on the project board `glance-labs` project `2`. Read
three signals before you claim one, in this order: board status, triage label,
priority. A later signal never rescues an issue an earlier one ruled out.

An issue you were asked to do by number is already picked. These rules choose
one when nobody did.

## Board status

| Status | What it means for you |
|---|---|
| `Todo` | Scoped and unclaimed. This is the only status you pick from. |
| `In Progress` | Someone is already on it. Never take it. |
| `Human Triage` | A human still has to decide what this is. Leave it. |
| `Ice Box` | Deferred on purpose. Do not revive it without asking. |
| `Done` | Finished. Nothing to do. |

Status lives on the board, not on the issue, so `gh issue list` cannot see it.
The board covers more than one repository, so filter by this one:

```sh
gh project item-list 2 --owner glance-labs --limit 300 --format json \
  --jq '.items[] | select(.status == "Todo"
          and .content.repository == "glance-labs/glance-guard") |
        "\(.content.number)  \(.labels // [] | join(","))  \(.content.title)"'
```

`--format json` carries the full body of every issue, so filter with `--jq` and
never print the raw output. A misspelled status matches nothing and prints an
empty list, not an error. Check an empty `Todo` list before you believe it.

An issue with an open pull request that closes it is taken, even when its status
still reads `Todo`.

## Triage label

- **`ready-for-agent`:** fully specified. Take it.
- **`ready-for-human`:** a person has to do it. Never take it, whatever its
  priority.
- **`needs-triage` or `needs-info`:** not scoped yet, whatever the board says.
  Leave it.

## Priority

| Label | Meaning |
|---|---|
| `p0` | Drop everything: broken for users, or blocking |
| `p1` | Next up: the default for work that should happen |
| `p2` | Eventually: real, but nothing waits on it |
| `p3` | Below `p2` |

Take the highest priority available, not the most interesting issue. An issue
with no priority label comes after `p3`. Within one priority, take the lowest
number.

## Claiming it

Assign yourself before you write any code, so the next agent sees the issue is
gone:

```sh
gh issue edit <number> --repo glance-labs/glance-guard --add-assignee @me
```

Then move the board card to `In Progress`.
