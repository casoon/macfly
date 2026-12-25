---
title: MCP & AI Agents
description: Connect MacFly to Claude Desktop, Cursor, Codex, or custom agents using the built-in stdio MCP server or compact CLI output.
order: 3
---

> **No macOS rights for the client:** start `macfly broker serve` yourself and set
> `MACFLY_BROKER=1` for the MCP server; tool calls then run in the broker. See
> [Broker](../broker/).

MacFly gives you two clean integration paths from the **exact same binary**:

1. **CLI-first (`--format agent`):** Ideal for terminal agents, local LLM
   pipelines, and shell scripts — zero daemon overhead, works directly with
   pipes and files.
2. **Built-in `stdio` MCP server (`macfly mcp`):** Ideal for desktop clients
   like Claude Desktop, Cursor, Antigravity, or local MCP-capable runners.

## First-class use case: Local AI (Zero Cloud Transfer)

MacFly is **completely model-independent** — it does not bundle or require any
cloud API key. That makes it a natural fit for **local LLMs running on Apple
Silicon** (such as Ollama, LM Studio, `llama.cpp`, or MLX):

- Your emails, personal notes, calendar events, and reminders **never leave your
  Mac** — no accidental data transfer to ChatGPT, Claude, or other cloud
  providers.
- Even when you *do* choose a cloud model for specific tasks, MacFly's
  read-side DLP firewall and `deny_folders` / `deny_mailboxes` policies act as
  an explicit safety net before any text leaves your machine.

## MCP client configuration

### Claude Code

```bash
claude mcp add macfly -- macfly mcp --profile default
```

Or install the plugin, which brings the MCP server, the skill and three commands
in one step (the `macfly` binary must already be installed and in your `PATH`):

```text
/plugin marketplace add casoon/macfly
/plugin install macfly@macfly
```

| Command | What it does |
|---|---|
| `/macfly:mail-triage [account]` | Measures the inbox, groups by sender, proposes rules and prepares a `mail_move_batch` plan |
| `/macfly:daily-brief` | Read-only morning briefing from Calendar, Reminders, Mail and Notes |
| `/macfly:notes-cleanup` | Audits Notes and proposes a cleanup plan |

The plugin changes nothing on its own: every write is still a plan that you
approve with `macfly plan approve` in your terminal. It does not start a broker;
to use one, run the plugin's server through your own `claude mcp add` line with
`--broker` instead.

### OpenAI Codex CLI

```bash
codex mcp add macfly -- macfly mcp --profile default
```

Or add to `~/.codex/config.toml`:

```toml
[mcp_servers.macfly]
command = "macfly"
args = ["mcp", "--profile", "default"]
```

### Claude Desktop & Cursor (`mcpServers` JSON)

```json
{
  "mcpServers": {
    "macfly": {
      "command": "macfly",
      "args": ["mcp", "--profile", "default"]
    }
  }
}
```

## Available MCP tools (27 total)

| Tool | Scope | Purpose |
|---|---|---|
| `notes_overview` | Read | Accounts & hierarchical folder paths with note counts |
| `notes_audit` | Read | Empty folders, 1-note folders, duplicate titles, oldest notes |
| `notes_list` | Read | Filterable/searchable note metadata |
| `notes_read` | Read | Cleaned note text + DLP redaction + fidelity & revision hash |
| `mail_overview` | Read | Accounts, mailboxes (unread counts), Apple Mail signatures |
| `mail_list` | Read | Filterable/searchable inbox & mailbox messages |
| `mail_read` | Read | Cleaned mail body + DLP redaction + `untrusted_external` framing |
| `contacts_search` | Read | Search or list Apple Contacts (name, org, emails, phones) |
| `contacts_audit` | Read | Duplicate names, shared emails, and contacts without email/phone |
| `calendar_events` | Read | Upcoming events for the next N days, including occurrences of recurring events |
| `calendar_list` | Read | Calendars with write access, and the default target for new events |
| `reminders_list` | Read | Open or overdue reminders |
| `safari_tabs` | Read | Currently open Safari browser tabs (title & URL) |
| `photos_albums` | Read | Apple Photos albums with photo counts |
| `photos_list` | Read | Photos and videos with metadata (ID, filename, title, description, date, keywords, location); filter by album, keyword, date |
| `music_playlists` | Read | Apple Music playlists with type (playlist · smart · folder) and track count |
| `music_tracks` | Read | Library or playlist tracks with persistent ID (for `music_playlist_add`), artist, album, genre, year |
| `music_stats` | Read | Listening statistics from play counters: top tracks/artists/albums/genres, most skipped, rediscover, never played |
| `shortcuts_list` | Read | Available macOS Shortcuts & allowlist status |
| `context_daily_brief` | Read | 4-app morning briefing (events 48h, reminders, unread mails, recent notes) |
| `context_person` | Read | 360° dossier for a person/company across Contacts, Mail, Notes, Calendar & Reminders |
| `context_meeting_prep` | Read | Prepare for upcoming/matching calendar event with related contacts, mails & notes |
| `context_weekly_review` | Read | Weekly review of modified notes, unread mails, overdue tasks, events & Safari tabs |
| `plan_create` | Propose | Validate and store a proposed change plan (no execution); auto-approved if the profile's preset allows it |
| `plan_schema` | Read | Fields, risk level, tips and an example for every plan operation (also `macfly plan schema [action]`) |
| `plan_inspect` | Read | Inspect status, hash, and preview of a stored plan |
| `plan_apply` | Write | Execute a plan that is already approved (by the preset or by you); rejects pending plans |

## Built-in guidance for agents

The MCP server hands an introduction to the client when it connects (the
`instructions` of the MCP handshake): what MacFly does, the plan → approve →
apply flow, limits such as the `mail_list` scan window, typical tasks and a
one-line list of all plan operations. The `plan_schema` tool (or
`macfly plan schema [action]` in a terminal) returns the exact fields and an
example for every operation, so an agent can build a valid plan without reading
the source. The same text is part of the exported `SKILL.md`.

## Ready-to-use `SKILL.md` export

For terminal agents (Claude Code, Codex, Cursor, Antigravity), export a
tailored `SKILL.md` with one command:

```bash
macfly skill export --output ./.claude/skills/macfly
```

## Why `approve` is missing from MCP

This is intentional. Even if an agent is tricked by indirect prompt injection
inside an incoming email, it **cannot** approve a plan through MCP. Which plans
are approved automatically is decided by the profile's
[security preset](/macfly/docs/guide/plans-and-workflows/#security-presets)
(`strict`, `balanced` by default, or `open`) — never by the agent.

- **Auto-approved plans** (e.g. a new note or a mail draft under `balanced`)
  come back from `plan_create` with `"status": "approved"`; the agent runs them
  with `plan_apply`.
- **Everything else** comes back as `"status": "pending_approval"`. You review
  and approve it in your own terminal; approving applies the plan right away:

```bash
macfly plan inspect <plan-id>
macfly plan approve <plan-id>
```

Run `macfly policy --profile <name>` to see exactly what an MCP profile may do.
A separate `strict` profile for MCP clients is a good choice for sensitive
mailboxes.
