---
title: Tidying a Mail Inbox
description: Field guide for sorting a crowded Apple Mail inbox with rules, trusting a reviewed rule set for scheduled runs, and letting an agent (Claude, Codex) prepare it.
order: 4
---

A busy inbox is mostly notifications and newsletters. This guide walks through the
workflow that works in practice: measure first, write a few conservative rules, apply
them in reviewed batches, and only then let a daily job repeat them. Mails are only ever
**moved**, never deleted, so every step can be undone by moving them back.

## 1. Measure before touching anything

```bash
macfly mail overview                       # unread counts per mailbox
macfly mail list --account iCloud --scan-limit 600
macfly mail search "github" --scan-limit 600
```

`--scan-limit` sets how many of the newest mails are read per mailbox (defaults: list 150,
search 250). Group the result by sender to see which few senders cause most of the
noise; that is where rules pay off. Very large scans can hit `script_timeout_secs`
(45 s) — stay at or below ~600 mails or raise the timeout.

## 2. Create the target folders

Rules only move into folders that already exist. Create them with a plan; the operation
is low risk and idempotent:

```json
{"operations": [
  {"action": "mail_create_mailbox", "account": "iCloud", "name": "Notifications"},
  {"action": "mail_create_mailbox", "account": "iCloud", "name": "Newsletter"}
]}
```

```bash
macfly plan create --stdin < folders.json
macfly plan inspect <plan-id>
macfly plan approve <plan-id>             # only if the plan waits for approval; applies it right away
```

Use the built-in `Archive` folder for archiving instead of creating your own.

## 3. Write demo rules

Start with what you are sure about. Put the exceptions that need your attention into
`subject_excludes` so they stay in the inbox:

```json
"mail": {
  "rules": [
    { "name": "github", "account": "iCloud",
      "sender_contains": ["@github.com"],
      "subject_excludes": ["Action required", "Deployment review", "failed"],
      "move_to": "Notifications" },
    { "name": "releases", "account": "iCloud",
      "sender_contains": ["@crates.io", "@npmjs.com", "@pypi.org"],
      "move_to": "Notifications" },
    { "name": "newsletters", "account": "iCloud",
      "sender_contains": ["substack.com", "medium.com", "beehiiv.com"],
      "move_to": "Newsletter" },
    { "name": "notifications-after-30-days", "account": "iCloud",
      "mailbox": "Notifications", "older_than_days": 30, "only_read": true,
      "move_to": "Archive" }
  ]
}
```

The first matching rule wins and flagged mails are never moved. Full rule reference:
[Plans & workflows → Sorting rules](/macfly/docs/guide/plans-and-workflows/#sorting-rules).

## 4. Dry run, then apply in batches

```bash
macfly mail rules check --scan-limit 600   # hits per rule, nothing changes
macfly mail rules plan                      # creates a mail_move_batch plan
macfly plan inspect <plan-id>               # read the exact mails before approving
macfly plan approve <plan-id>               # terminal + code, or Touch ID; applies it right away
```

Check again afterwards: older mails that were outside the scan window show up as new
hits, so a second round is normal. If the count of an unexpected rule is high, refine the
rule (more `subject_excludes`) before approving; a changed rule only affects new plans.

## 5. Trust the reviewed rule set and schedule it

When the rules behave, record them once as trusted. This must happen in a terminal and
needs Touch ID (profile `approval: touch_id`/`system`) or a typed confirmation code, so an
agent cannot do it for you:

```bash
macfly mail rules trust                    # shows the rules and hits, asks for Touch ID or the code
macfly schedule install --name mail-triage --task mail-triage   # daily 07:30
```

From now on `macfly mail rules run` (and the daily job) approves and applies its own plans
while the rule hash matches, up to `--max-mails` (default 200) per run. Editing any rule
invalidates the trust; `macfly mail rules trust --revoke` withdraws it. Without trust the
job only prepares a plan that waits seven days for your approval. Every applied plan is
recorded in the audit journal. `mail.protect_senders` and `mail.protect_subjects` belong to
the trusted rule set: changing them ends the trust as well.

Each run ends with a summary (moved per folder, protected, skipped, plan id); the scheduled
job also posts a notification with counts and folder names, never subjects. If a run moved
too much, `macfly mail rules undo` prepares a plan that moves the mails back; you approve
it like any plan.

## 6. Let an agent set it up

Claude, Codex or any MCP client can do the analysis and drafting; you keep the decisions.
A prompt that works:

> Use macfly to tidy my iCloud inbox. Read-only first: run `mail overview` and a
> `--scan-limit 600` listing, group the unread mails by sender and propose conservative
> `mail.rules` with `subject_excludes` for anything that needs action. Create the
> missing target folders with a `mail_create_mailbox` plan and show me the rules before
> writing them to the config. Then run `mail rules check` and create the plan with
> `mail rules plan`. Do not approve anything — I approve in the terminal.

What an agent can and cannot do here:

| Step | Agent | You |
|---|---|---|
| Overview, listing, grouping by sender | yes | |
| Draft rules, run `mail rules check`, create plans | yes | review |
| Approve and apply a plan | no (needs terminal + code) | yes |
| `mail rules trust`, installing the schedule | no | yes |

## Large mailboxes (tens of thousands of mails)

An INBOX with 40,000 mails is slow in Apple Mail itself, and macfly talks to Mail through
AppleScript events. Mail answers them one at a time on a single thread, and an IMAP
account (iCloud, Gmail) syncs every move to the server. When the Mac is busy or after many
moves in a row, single calls take minutes and time out.

What macfly does about it:

- **Column reads:** a scan reads each property (subject, sender, read, flagged, date) for the
  whole mailbox in one event instead of five events per mail, so scanning thousands of mails
  takes seconds instead of minutes. Message IDs and `List-Unsubscribe` headers cannot be read
  that way; they are fetched one by one, only for mails that can match a rule.
- **Pacing:** before every scan and every block of 10 moves, macfly measures the Mac's load
  and how fast Mail answers. If the load per core is above 2.0 or Mail needs more than 5 s
  for a trivial call, it pauses ("paused: Mac busy ...") and checks again every 30 s. After
  `max_wait_secs` (30 minutes) it stops without an error: the command prints "Mail busy, try
  again later" and exits with 0, so the scheduled job does not fail. Between blocks it waits
  at least `pause_between_blocks_secs`, or half the duration of the previous block if that
  is longer.
- **Progress:** on a terminal `mail rules check/plan/run` and `plan apply` show a bar with
  block x/y and mails moved/total plus a status line ("arbeite" / "pausiert: Mac
  ausgelastet ..."). In a pipe, a log or with `--format json`/`agent`, the same information
  goes to stderr as plain lines, so JSON on stdout stays clean.

Tuning in the profile (all values optional, these are the defaults):

```json
"mail": {
  "pacing": {
    "enabled": true,
    "max_load_per_core": 2.0,
    "max_probe_secs": 5,
    "max_wait_secs": 1800,
    "pause_between_blocks_secs": 2
  }
}
```

Strategy that works on a huge INBOX:

1. **Sender rules first.** Newsletters, notifications and receipts come from a few hundred
   senders. Rules with `sender_contains` (and `subject_excludes` for anything that needs you)
   move the bulk and are easy to review.
2. **Then the long tail by age.** Add one rule for what is left:
   `older_than_days: 90` with `only_read: true` and `move_to: "Archive"`. Unread and flagged
   mails never match.
3. **Run it repeatedly.** Each `mail rules run` moves at most `--max-mails` (default 200)
   mails of a trusted run. Raise the cap deliberately with `mail rules trust --max-mails`,
   or let the daily job work through the backlog.
4. **Nothing is deleted.** Rules only move mails between folders of the same account, and
   `mail rules undo` moves them back.

If a block still times out or Mail stays busy, macfly reports how many mails were already
moved. Those mails stay where they are, and the plan is marked `partially_applied`. Continue
it with `macfly plan apply <plan-id> --resume` (moved mails are skipped), take it back with
`macfly mail rules undo --plan <plan-id>`, or run `mail rules run` again, which scans afresh.

## Pitfalls seen in practice

- **Timeouts on big batches:** moves are batched into a single Mail call and the timeout
  scales with the batch size; scans of ~2000 mails can still exceed 45 s.
- **Mail is busy:** while Mail processes an approved batch, other macfly calls may time
  out. Wait for the plan to finish and retry.
- **Unread counts lag:** `mail overview` can trail behind a large move; trust the hit
  count of `mail rules check`.
- **Stale plans:** unapproved plans expire after their TTL (7 days for rule plans) and are
  never applied on their own.
