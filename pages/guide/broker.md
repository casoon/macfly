---
title: Broker
description: Let AI agents use macFly without giving them macOS Automation rights.
order: 9
---

macOS ties the permission to control Notes, Mail and other apps to the program
that asks. If an AI agent runs `macfly` itself, the agent needs those rights.
The broker moves them to one process you start yourself: the agent only talks
to a private socket.

```bash
# in a terminal that has the Automation rights (you start it, you stop it)
macfly --profile mcp broker serve

# the agent runs, without any macOS rights of its own
export MACFLY_BROKER=1            # or pass --broker per call
macfly --format agent notes list
macfly plan create --stdin < plan.json
```

The MCP server can use the broker too, so a desktop client such as Claude Desktop
needs no macOS rights either:

```json
{
  "mcpServers": {
    "macfly": {
      "command": "macfly",
      "args": ["mcp"],
      "env": { "MACFLY_BROKER": "1" }
    }
  }
}
```

`macfly mcp` then only speaks the protocol; every tool call goes to the broker, which
runs it with its own profile. The tools are the same as without the broker (reading,
context packs, `plan_create`, `plan_inspect`, `plan_apply`), and approval stays out of
reach.

The socket is `~/.local/share/macfly/broker.sock` (`0600`, in a `0700` folder).
Use `broker serve --socket <path>` for another place; the path must be shorter
than about 100 characters. `MACFLY_BROKER` can also be a socket path, and `0`
turns it off.

## What the broker allows

- **Allowed:** the reading and context commands (`notes`, `mail`, `calendar`,
  `reminders`, `music`, `photos`, `safari`, `contacts`, `context`, `report`,
  `index`, `hygiene`, `shortcuts`, `doctor`, `policy`, `history`) and
  `plan create`, `list`, `inspect` and `apply`.
- **Never:** `plan approve` (approval stays with you in a terminal), `config`,
  `skill`, `schedule`, `mcp`, `agent` and `broker` itself.
- **Fixed by the broker:** profile and config come from how you started it.
  A client that passes `--profile`, `--config`, `--no-redact`, `--raw-html` or
  `--broker` is refused, so an agent cannot pick a more permissive profile.
- **Files:** `--output` and `--csv` need an absolute path (or `~/…`) that
  `export.allow_dirs` permits, by default your home folder without `~/Library`.
  Only new files and new or empty folders are accepted, and nothing hidden
  (`~/.zshenv`).
- **Time:** a command may run for 10 minutes, `plan apply` and `mail rules run`
  for 4 hours.

Every command runs as a normal `macfly` process under the broker, so scopes,
DLP redaction, plan hashes and the journal behave exactly as without it.

## Limits

- The broker protects the macOS rights, not your user account: any process of
  your user can open the socket and use the commands above.
- Tool calls run in the broker's own process with its profile, so the profile the
  broker was started with decides what the MCP client may see.
- The approval is not yet bound to the plan hash (Touch ID asks you, but does
  not sign the hash). That would need a separately signed helper.
