---
title: Plans & Workflows
description: How MacFly's transactional Plan → Inspect → Approve → Apply lifecycle works, with JSON examples for all supported operations.
order: 2
---

MacFly never mutates your Apple Notes or Apple Mail directly from a single
unverified command. Every write is a plan with up to four steps — how many of
them need you depends on the profile's [security preset](#security-presets).

1. **Create:** `macfly plan create --input plan.json` (or `--stdin`, or
   `plan_create` over MCP) validates all operations against your profile scopes,
   computes a canonical SHA-256 `plan_hash`, sets a TTL (default 15 minutes),
   and writes the plan to `~/.local/share/macfly/plans/` (`0600`). If the preset
   allows every operation, the plan is created as `approved`
   (`approved_by: "preset:balanced"`); otherwise it waits as `pending_approval`.
2. **Inspect:** `macfly plan inspect <plan-id>` displays status, risk level,
   reversibility, hash, and **full-content previews** (complete Apple Mail draft
   bodies, line-by-line Apple Notes additions, and high-risk Shortcut warnings).
3. **Approve (only for `pending_approval`):** `macfly plan approve <plan-id>`
   requires an interactive terminal, shows the full preview and asks you to type
   a random 6-character code that is only shown there — never in plan output,
   JSON or MCP responses. Once the code is right, the plan is applied
   immediately; `--no-apply` only approves it.
4. **Apply (with lock & `--resume`):** `macfly plan apply <plan-id>` (or
   `plan_apply` over MCP) runs only approved plans, for example those approved by the
   preset or with `approve --no-apply`. It acquires an
   exclusive `.lock` file against duplicate runs, re-verifies plan integrity and
   optional note revisions, executes operations sequentially while persisting
   progress after each step, and appends a record to
   `~/.local/share/macfly/journal.jsonl` (`macfly history`). If a multi-step plan
   stops mid-way, it is marked `partially_applied` and can be continued cleanly
   with `macfly plan apply <plan-id> --resume` (note: Apple app mutations are
   resumable, not full atomic rollbacks). Mail batches record their progress block
   by block, so a batch that stopped halfway continues with the remaining mails.
   An approval that expired before the plan started cannot be resumed.

Unknown fields in a plan are an error, so a typo such as `due_date` instead of `due` is
reported instead of ignored. Dates that do not exist are refused as well.

## Security Presets

Each profile has a `preset` that decides which plans run without asking you.
`macfly config init` asks once; without a config, `balanced` applies.
`macfly policy` explains the active rules in plain language.

| Preset | Runs automatically | Needs your approval |
|---|---|---|
| `strict` | nothing | every change |
| `balanced` (default) | `notes_create`, `notes_create_folder`, `mail_create_draft`, `mail_create_mailbox`, `mail_mark_read`, `mail_flag`, `reminders_create`, `reminders_complete`, `reminders_reschedule`, `calendar_create_event`, `music_playlist_add` — up to 5 operations per plan | `notes_append`, `notes_move`, `notes_move_folder_contents`, `notes_delete_empty_folder`, `mail_move`, `mail_move_batch`, `mail_save_attachments`, `reminders_move`, `calendar_update_event`, `photos_export`, `photos_import`, `files_trash`, `calendar_delete_event`, `shortcuts_run`, and any plan with more than 5 operations |
| `open` | additionally `notes_append`, `notes_move`, `notes_move_folder_contents`, `notes_delete_empty_folder`, `mail_move`, `mail_move_batch`, `mail_save_attachments`, `reminders_move`, `calendar_update_event`, `photos_export` — in any number | `photos_import`, `files_trash`, `calendar_delete_event`, `shortcuts_run` |

In every preset, scope rules (`deny_folders`, `deny_mailboxes`, allowlists) and
DLP redaction apply, mails are only ever saved as drafts, and every applied plan
is journaled. A denied folder or mailbox includes everything below it, and Apple Notes
is asked for the note's real folder before anything is changed. `--no-redact` and
`--raw-html` only work in an interactive terminal.

```json
{
  "default_profile": "default",
  "profiles": {
    "default": { "preset": "balanced" },
    "mcp": { "preset": "strict" }
  }
}
```

## Touch ID approval

By default you approve a plan by typing its random code. With
`"approval": "touch_id"` in a profile, `macfly plan approve` shows the macOS
Touch ID prompt (with the plan ID and the start of its hash) instead. The plan
is then recorded as `approved_by: "human:touch_id"`. A terminal is still
required, and without a Touch ID sensor macFly falls back to the code.

On a Mac without Touch ID (or if you prefer your Apple Watch or login
password), use `"approval": "system"`. macOS then shows its standard
authentication dialog and accepts any of the three; the plan is recorded as
`approved_by: "human:system_auth"`.

```json
{
  "profiles": {
    "default": { "preset": "balanced", "approval": "touch_id" }
  }
}
```

## Supported Operations

### Apple Notes

```json
{
  "summary": "Organize project notes and clean empty folder",
  "operations": [
    {
      "action": "notes_create_folder",
      "account": "iCloud",
      "name": "Projects",
      "parent_folder": "10 · Work"
    },
    {
      "action": "notes_move",
      "note_id": "x-coredata://.../ICNote/p123",
      "expected_revision": "sha256:9f86d081884c7d65",
      "destination_folder": "10 · Work/Projects"
    },
    {
      "action": "notes_move_folder_contents",
      "source_folder_id": "x-coredata://.../ICFolder/p45",
      "source_folder_path": "Old Inbox",
      "destination_folder_path": "00 · Inbox"
    },
    {
      "action": "notes_create",
      "folder": "10 · Work/Projects",
      "title": "Weekly Summary",
      "body": "Key milestones and open questions."
    },
    {
      "action": "notes_append",
      "note_id": "x-coredata://.../ICNote/p123",
      "expected_revision": "sha256:9f86d081884c7d65",
      "text": "Follow-up: confirm release date."
    },
    {
      "action": "notes_delete_empty_folder",
      "folder_id": "x-coredata://.../ICFolder/p45",
      "folder_name": "Old Inbox"
    }
  ]
}
```

> **Safety guarantees:** `notes_move` and `notes_move_folder_contents` move
> native note objects losslessly (preserving attachments, tables, checklists,
> and `applenotes://` links). `notes_delete_empty_folder` aborts if the folder
> still contains any note or any active subfolder.

### Apple Mail

```json
{
  "summary": "Prepare reply draft and mark processed mail as read",
  "operations": [
    {
      "action": "mail_create_draft",
      "to": ["partner@example.org"],
      "cc": [],
      "subject": "Re: Project timeline",
      "body": "Thanks for the update — the proposed dates work well for us."
    },
    {
      "action": "mail_mark_read",
      "local_id": "12345",
      "expected_subject": "Re: Project timeline",
      "account": "Work",
      "mailbox": "INBOX",
      "read": true
    },
    {
      "action": "mail_move",
      "local_id": "12345",
      "expected_subject": "Re: Project timeline",
      "account": "Work",
      "from_mailbox": "INBOX",
      "to_mailbox": "Archive"
    }
  ]
}
```

> **Mail signatures:** `mail_create_draft` automatically attaches your
> configured Apple Mail signature (`signature.source = "apple-mail"`) and opens
> the message as a **draft** for human review — MacFly never sends emails
> unattended.

### Mail triage and attachments

```json
{
  "summary": "Archive newsletters and keep the invoices",
  "operations": [
    {
      "action": "mail_move_batch",
      "account": "iCloud",
      "from_mailbox": "INBOX",
      "to_mailbox": "Archive",
      "messages": [
        { "local_id": "122070", "subject": "Weekly digest" },
        { "local_id": "122077", "subject": "Your receipt" }
      ]
    },
    {
      "action": "mail_flag",
      "account": "iCloud",
      "mailbox": "INBOX",
      "messages": [{ "local_id": "122081", "subject": "Contract draft" }],
      "flagged": true
    },
    {
      "action": "mail_save_attachments",
      "account": "iCloud",
      "mailbox": "INBOX",
      "messages": [{ "local_id": "122090", "subject": "Invoice 2026-114" }],
      "destination": "~/Documents/Invoices",
      "ext": ["pdf"]
    }
  ]
}
```

> **Every mail is addressed by ID and subject.** The subject is a check: if the mail with
> that ID has a different subject (a wrong, invented or outdated ID), macFly leaves it
> untouched and reports it. Without a subject the plan is refused. Take both from
> `mail list`, `mail search` or `mail audit`. A mail gets a new ID when it moves to
> another mailbox.
>
> `mail_move_batch` moves many messages as one operation, so a clean-up plan stays
> readable and does not count as dozens of operations. Nothing is deleted. Saved
> attachments never overwrite a file (a number is appended) and the journal records a
> SHA-256 for each one. The target folder follows `export.allow_dirs`.

#### Sorting rules

Rules in the profile (`mail.rules` in `config.json`) sort a mailbox the same way, every
time. They never move anything themselves: `mail rules check` only counts, and
`mail rules plan` turns the hits into a `mail_move_batch` plan that you approve.

```json
"mail": {
  "rules": [
    { "name": "github", "account": "iCloud",
      "sender_contains": ["@github.com"], "move_to": "Notifications" },
    { "name": "old-releases", "account": "iCloud",
      "sender_contains": ["@crates.io", "@npmjs.com"],
      "older_than_days": 30, "only_read": true, "move_to": "Archive" }
  ]
}
```

- Criteria are combined with AND (`sender_contains`, `subject_contains`, `older_than_days`,
  `only_read`); inside a list one match is enough. At least one criterion is required.
- `subject_excludes` keeps matching mails in place (for example `Run failed` or
  `Action required`), so mails that need you are not filed away.
- `list_unsubscribe: true` matches mails that carry a `List-Unsubscribe` header (newsletters
  and bulk mail), `false` the opposite. It is a criterion of its own, so it works without
  sender lists. macfly reads the headers only when a rule uses it, never the mail body,
  and only for mails that already match the rule's other criteria (roughly 15-50 ms per
  such mail).
- The first matching rule wins. Flagged mails are never moved.
- `mail.protect_senders` and `mail.protect_subjects` (lists of substrings, case-insensitive,
  matched like `sender_contains`) protect mails from every rule. Such mails stay in place
  and `mail rules check` reports how many each rule left alone. There are no built-in
  protections, so the behaviour is exactly what you configured. Protecting contacts or
  VIPs is not implemented (Apple Mail's scripting interface has no cheap lookup for it).

```json
"mail": {
  "protect_senders": ["@bank.example", "security@"],
  "protect_subjects": ["invoice", "action required", "security"]
}
```
- The target mailbox must already exist in the same account; rules for a missing target
  are skipped and reported. Create it first with a `mail_create_mailbox` plan.
- `--scan-limit` (default 5000) sets how many of the newest mails per mailbox are checked.
  The scan reads whole property columns (subject, sender, read, flagged, date) in one Apple
  Event each, so its cost depends on the mailbox size, not on the limit; raise it to cover
  the whole mailbox. `script_timeout_secs` still bounds every single Mail call.
- `mail.pacing` makes long runs considerate towards Apple Mail. Before every scan and
  every block of 10 moves, macfly measures the load per core and the time Mail needs for a
  trivial call. It pauses while the load per core is above `max_load_per_core` or Mail is
  slower than `max_probe_secs`, re-measures every 30 s, and gives up after `max_wait_secs`
  without an error (message "Mail busy, try again later", exit code 0, so scheduled jobs do
  not fail). `pause_between_blocks_secs` is the minimum pause between blocks; it grows to
  half the duration of the previous block when Mail is slow. All fields are optional:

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

  `mail rules check/plan/run` and `plan apply` show progress on stderr (a bar on a
  terminal, plain lines otherwise and with `--format json`/`agent`). If a block fails or
  macfly gives up while moving, it reports how many mails were already moved; they stay
  moved. Continue with `plan apply <plan-id> --resume`, or run `mail rules run` again to
  scan afresh and plan only the rest. See
  [Large mailboxes](/macfly/docs/guide/cleaning-up-mail/#large-mailboxes-tens-of-thousands-of-mails).
- `macfly schedule install --name mail-triage --task mail-triage` runs `macfly mail rules
  run` every day (default 07:30) and needs the Mac to be on at that time. Without trust
  it only prepares a plan that waits seven days for your approval.

##### Starter rules and adding rules

`macfly mail rules init --template <notifications|newsletters|archive-old> --account iCloud
[--target Folder]` prints a ready rule as JSON and writes nothing. Review or edit it, then
`macfly mail rules add --file rules.json` (or `--stdin`) appends the rules to the profile.
`add` validates them, shows them and asks `y/N` on the terminal; it first copies
`config.json` to `config.json.bak-<timestamp>`. Without a terminal it refuses, because a
config change is persistent and needs a human. New rules end an existing trust.

##### Trusting a rule set

`macfly mail rules trust` (terminal only, you type a confirmation code) records a hash of
the current rules. While the hash matches, `mail rules run` approves and applies its own
move plans, so the daily job needs no further approval:

- Only `mail_move_batch` plans from exactly these rules qualify; nothing is deleted and
  every move can be undone by moving the mails back.
- A run may move at most `--max-mails` mails (default 200); a larger plan waits for you.
- Changing any rule (senders, exclusions, target, age) invalidates the trust until you
  confirm the new rule set. `macfly mail rules check` shows whether trust is active, and
  `macfly mail rules trust --revoke` withdraws it.
- `mail.protect_senders` and `mail.protect_subjects` are part of the trusted rule set:
  removing a protected sender would let a rule move more mails, so any change to these
  lists ends the trust too.
- Every applied plan is written to the audit journal with `trusted:mail-rules` as the
  approver.
- Confirmation: with `approval` set to `touch_id` (or `system`) in the profile, `trust`
  asks for Touch ID instead of the code and falls back to the code when Touch ID is
  unavailable. It still requires a terminal, so an agent cannot confirm for you.

##### Summary, notification and undo

After every `mail rules run` macfly prints a short summary: mails moved per target folder,
how many were protected or skipped (target folder missing), and the plan id. The same line
goes to the audit journal (status `summary`). With `--notify` it also sends a macOS
notification; the `mail-triage` schedule passes it (reinstall an older schedule to pick it
up). Notifications contain counts and folder names only, never subjects.

`macfly mail rules undo [--plan <id>]` reverses the last (or the given) applied rules run.
`mail rules plan/run` record the message ids, subjects and source mailbox of every plan;
undo finds those mails in the target folder again (by RFC message id, because Apple Mail
may assign new ids when it moves a mail) and creates a normal `mail_move_batch` plan back
to the source folder. Approve it like any plan (`macfly plan approve`). Trusted
auto-approval refuses undo plans. Mails that left the target folder meanwhile are skipped
and reported; `--scan-limit` (default 1000) bounds the search.

### Reminders and Calendar

```json
{
  "summary": "Tidy reminders and block focus time",
  "operations": [
    {
      "action": "reminders_complete",
      "reminders": [{ "id": "x-apple-reminder://ABC", "title": "Old task" }]
    },
    {
      "action": "reminders_reschedule",
      "reminders": [{ "id": "x-apple-reminder://DEF", "title": "Call back" }],
      "due": "2026-12-14T09:00"
    },
    {
      "action": "reminders_move",
      "reminders": [{ "id": "x-apple-reminder://GHI", "title": "Fence" }],
      "to_list": "Someday"
    },
    {
      "action": "calendar_create_event",
      "calendar": "Work",
      "title": "Focus: proposal",
      "start": "2026-12-03T14:00",
      "end": "2026-12-03T16:00",
      "alerts": [{ "minutes_before": 1440 }, { "minutes_before": 15 }]
    },
    {
      "action": "reminders_create",
      "list": "Work",
      "title": "Send invoice",
      "due": "2026-12-24",
      "remind_at": "2026-12-23T09:00"
    }
  ]
}
```

> Reminders are referenced by ID and title; an item whose title changed since the audit
> is skipped and reported. A reminder gets a new ID when it moves to another list. Reminders are never deleted. `calendar_create_event` has no
> attendees, so no invitations are sent. Times are local, `YYYY-MM-DDTHH:MM`.

**Reminders.** `due` sets the due date (`YYYY-MM-DD` makes it all-day) and, on its own, the
notification as well. `remind_at` sets a separate time for the notification. `priority`
(`low`, `medium`, `high`) and `flagged` are optional. An unknown list is an error, nothing is
created in the default list instead.

`remind_at` needs one more macOS permission: access to Reminders for your terminal, in
addition to Automation. macOS asks on first use; if it is missing, nothing is created and the
error names the place: System Settings → Privacy & Security → Reminders.

**New events.** `macfly calendar list` shows the calendars you can write to; without
`calendar` the first writable one is used. Beyond the example above:

- `all_day: true` with plain dates; `end` is the last day.
- `alerts` before the start (`minutes_before`) or at a fixed time (`at`), as often
  as you like. For all-day events minutes count from 00:00, so `900` means 9:00
  on the day before.
- `recurrence` as an iCalendar RRULE; the preview shows it in plain words. `url` is
  optional.
- Alerts come on top of the calendar's default alert.
- A sound for an alert and the event status are not available: Calendar does not accept them
  from scripts.
- If the calendar already has an event with the same title and start, the plan carries a
  warning.

```bash
macfly calendar add --title "Deadline" --date 2027-03-01 --all-day \
  --alert 2w --alert 1d
```

**Changing and deleting events.** `calendar_update_event` and `calendar_delete_event` take
`calendar`, `uid` and `title` from `macfly --format json calendar events`; the title is a
safety check. New alerts are added; existing ones stay, because Calendar does not let scripts
remove them. Events with attendees are refused, because a change would notify them. A
recurring event changes only as a whole (`whole_series: true`), and a series with
individually edited occurrences has to be changed in Calendar. Deleting is final and
always needs your approval.

```json
{
  "summary": "Remind me an hour earlier",
  "operations": [
    {
      "action": "calendar_update_event",
      "calendar": "Work",
      "uid": "ABC-123",
      "title": "Focus: proposal",
      "alerts": [{ "minutes_before": 60 }]
    }
  ]
}
```

**Recurring events in lists.** `calendar events` and `calendar conflicts` include the
occurrences of a series. If a single occurrence was moved to another day, its original day
still appears, because Calendar does not expose the link. Series with a rule MacFly cannot
evaluate are named in `unexpanded_series`.

### Apple Photos import

```json
{
  "summary": "Import the Lightroom export",
  "operations": [
    { "action": "photos_import", "source_dir": "~/Pictures/LR-Export", "album": "Archive", "recursive": true }
  ]
}
```

> `photos_import` is high risk and always needs approval: Photos keeps the pictures, and
> only its Recently Deleted album undoes an import. `macfly photos import --from …`
> prints a report first (file types, how many have an embedded capture date).

### Apple Music

```json
{
  "summary": "Rediscovered favourites",
  "operations": [
    {
      "action": "music_playlist_add",
      "playlist": "Rediscovered",
      "track_ids": ["6F6FF4727005BF1E", "A62BA311354E332D"]
    }
  ]
}
```

> `music_playlist_add` creates the playlist if it does not exist and adds the
> tracks by persistent ID (from `macfly music tracks` or `music_stats`). IDs
> that are no longer in the library are skipped and reported. See
> [Apple Music](../music/).

### Files

```json
{
  "summary": "Clear old installers",
  "operations": [
    { "action": "files_trash", "paths": ["~/Downloads/old.dmg"], "label": "old installers" }
  ]
}
```

> `files_trash` moves items to the Trash through Finder, only below
> `hygiene.allow_dirs`. It always needs approval. See
> [Workspace hygiene](../hygiene/).
