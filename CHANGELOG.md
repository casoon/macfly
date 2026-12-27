# Changelog

All notable changes to MacFly are documented in this file.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

## [0.15.0] - 2026-12-27

### Added

- **Calendar:** `calendar_create_event` and `calendar add` support alerts, all-day events, recurrence and URL; the plan warns if the same event already exists. Details: [Plans & workflows](https://casoon.github.io/macfly/docs/guide/plans-and-workflows/#reminders-and-calendar).
- **Calendar:** `calendar_update_event` and `calendar_delete_event` change or remove events without attendees; deleting always needs approval.
- **Calendar:** `calendar list` (MCP: `calendar_list`) shows the calendars, which ones are writable, and the default target.
- **Install:** every release ships a shell installer (`macfly-installer.sh`) that verifies the SHA-256 checksum and installs into `~/.local/bin`. Details: [Getting Started](https://casoon.github.io/macfly/docs/guide/getting-started/).
- **Plugin:** a Claude Code plugin brings the MCP server, the MacFly skill and the commands `/macfly:mail-triage`, `/macfly:daily-brief` and `/macfly:notes-cleanup`. Install with `/plugin marketplace add casoon/macfly`. A test keeps the bundled skill and version in step with the binary. Details: [MCP & agents](https://casoon.github.io/macfly/docs/guide/mcp-and-agents/).
- **Releases:** a CycloneDX SBOM (`macfly.cdx.xml`), binaries built with `cargo auditable`, and signed build provenance for every release file including the installer.
- **Reminders:** `reminders_create` sets a due date with notification, a separate notification time (`remind_at`, needs access to Reminders in the privacy settings), priority and flag. Details: [Plans & workflows](https://casoon.github.io/macfly/docs/guide/plans-and-workflows/#reminders-and-calendar).

### Changed

- **Broker:** `--output` and `--csv` accept only new files and new or empty folders inside the allowed export folders; `plan apply` and `mail rules run` may take 4 hours instead of 10 minutes. Details: [Broker](https://casoon.github.io/macfly/docs/guide/broker/).
- **Calendar, Reminders:** times in the output (`start_at`, `end_at`, `due_at`) are local with UTC offset, e.g. `2026-12-03T14:00:00+01:00`, instead of UTC.
- **CLI:** the release binary is about 14 % smaller (thin LTO, one codegen unit).
- **CLI:** runemark 1.0 (was 0.12).
- **CLI:** `mail rules check/plan/run` and `plan apply` show steps (read mailboxes and check rules, move mails) with a spinner and the result per step instead of a progress bar; pauses of a busy Mac appear as notices, in a pipe or log each step is two lines plus block lines.
- **Index:** every profile has its own search index; run `macfly index update` once after the upgrade.
- **Mail:** changing `mail.protect_senders` or `mail.protect_subjects` ends the trust of a rule set; if you use them, confirm once more with `macfly mail rules trust`.
- **Mail:** the JSON of `mail rules run` carries the counts in `run_summary`; `summary` stays the text of the plan.
- **Notes:** `notes_append` refuses notes with attachments or images, because appending rewrites the whole text.
- **Pages:** the project site uses the current shared theme (0.30.4).
- **Pages:** the footer links the matching CASOON service page.
- **Plans:** unknown fields and impossible dates are errors instead of being ignored or shifted, e.g. `due_date` instead of `due`, or 30 February.
- **Releases:** releases are built by dist; the archives keep their names, but `macfly` now sits in a folder `macfly-<target>/` together with README, licences and changelog, and the combined checksum file is `sha256.sum` instead of `SHA256SUMS`. `install.sh` hands over to the release installer and still honours `MACFLY_VERSION` and `INSTALL_DIR`.
- **Contributors:** `Cargo.lock` is part of the repository, so releases build with fixed dependency versions.

### Fixed

- **Calendar:** `calendar conflicts` finds overlaps again; `calendar events` returns end, all-day flag and location, which were always empty.
- **Calendar:** `calendar events` includes the occurrences of recurring events, not only the first one.
- **Calendar:** `calendar events` includes events that began in the last 31 days and are still running, ends at midnight of the last day, and stays correct across daylight saving changes.
- **CLI:** `context meeting-prep` no longer picks an event that is already over.
- **CLI:** `report daily-brief` and `report weekly-review` refuse `.md` instead of writing Typst into it; senders such as `Name <a@b.example>` no longer break PDF reports.
- **CLI:** `schedule install` passes `--config` on to the scheduled run and reports when macOS does not accept the schedule.
- **Contacts:** `contacts audit` finds duplicate names that differ only in upper and lower case.
- **Hygiene:** a folder counts as used when anything inside it was used; a symlink is refused instead of moving its target to the Trash.
- **Import:** CSV with semicolons or tabs and with stray quotes, Markdown with Windows line endings, and HTML entities are read correctly; a checklist from `reminders export` keeps lists and due dates.
- **Mail:** a batch that stops halfway can be continued with `plan apply --resume` and taken back with `mail rules undo`; before, it counted as failed although mails had moved.
- **Mail:** `mail_create_draft` uses the address of the given `account`; `mail list` no longer skips further accounts once the first one fills the limit, and unreadable mailboxes are named in `unreadable_mailboxes`.
- **Mail:** a mail that cannot be moved no longer stops the rest of a batch.
- **Mail:** `mail rules` skips and names a mailbox that Mail cannot read, instead of stopping the whole run.
- **Mail:** `mail rules` finds target folders whose name has umlauts. Mail stores `Verträge` decomposed (a + U+0308), a rule usually has the composed `ä`; names are now compared in the same Unicode form and the move uses the name Mail knows. Before, such rules reported "target folder missing" and skipped.
- **Music:** `music_playlist_add` creates no empty playlist when no track is found, and skips tracks the playlist already has.
- **Plans:** a lock left behind by a stopped run no longer blocks the plan.
- **Reminders:** all-day reminders due today are no longer listed as overdue; unreadable lists are named in `unreadable_lists`.
- **Reminders:** `reminders_create` stops with an error if the list does not exist, instead of using the default list.

### Security

- **Broker:** clients can no longer overwrite files with `--output` or write into hidden folders, and cannot read unredacted notes with `--raw-html`.
- **Dependencies:** `serde_json` 1.0.157 (was 1.0.154) fixes RUSTSEC-2026-0649, RUSTSEC-2026-0650 and RUSTSEC-2026-0659.
- **DLP:** card numbers next to other digits (such as an expiry date), PGP keys and cut-off private keys are redacted; note titles, mail subjects and Shortcut output are redacted too.
- **Index:** a search returns only what the current profile may read.
- **Notes:** `deny_folders` covers subfolders at every level, applies the default protection when a profile has no `notes` block, and is checked against the real folder of a note before any change.
- **Plans:** `--resume` no longer runs a plan whose approval expired before it started; the approval preview shows mail subjects and every new reminder, and line breaks in names cannot fake further steps.
- **Scopes:** denied folders and mailboxes match regardless of Unicode form (`Verträge`), and exports cannot reach `~/Library` through another spelling or a symlink.

## [0.14.0] - 2026-12-05

### Added

- **CLI:** `macfly mail rules check|plan|run|undo|init|add|trust`: sorting rules for the inbox (`mail.rules`: sender, subject, `subject_excludes`, age, read state, `list_unsubscribe` → target mailbox; first match wins, flagged mails never move). `mail.protect_senders` and `mail.protect_subjects` keep mails out of every rule. Details: [Plans & workflows](https://casoon.github.io/macfly/docs/guide/plans-and-workflows/#sorting-rules).
- **Mail:** `macfly mail rules trust` binds approval to the exact rule set (terminal only, Touch ID or typed code, capped at `--max-mails`, revoked by any rule edit); then `mail rules run` and the daily `schedule --task mail-triage` apply plans themselves. Moves only, nothing is deleted.
- **Mail:** `mail rules run` prints a summary per target folder, logs it to the audit journal and notifies with `--notify`; `mail rules undo` plans the way back (always needs normal approval).
- **Plans:** `mail_create_mailbox` creates a mail folder (low risk; an existing folder is left alone).
- **Mail:** large mailboxes: the scan reads whole property columns instead of five events per mail (thousands of mails in seconds), `mail_move_batch` runs in blocks of 10 with a timeout per block, and the new `mail.pacing` settings wait while the Mac or Mail is busy (exit code 0 with "Mail busy, try again later"). Details: [Tidying a Mail Inbox](https://casoon.github.io/macfly/docs/guide/cleaning-up-mail/#large-mailboxes-tens-of-thousands-of-mails).
- **CLI:** `mail rules check/plan/run` and `plan apply` show a progress bar on stderr (plain lines with `--format json` or `agent`); `mail list` and `mail search` accept `--scan-limit`.
- **Docs:** guide [Tidying a Mail Inbox](https://casoon.github.io/macfly/docs/guide/cleaning-up-mail/), a cookbook use case for inbox rules, a German start page at `/de/` with a language switch.

### Changed

- **Mail:** the default `--scan-limit` of `mail rules check/plan/run` is 5000 (was 500); `mail_move_batch` and `mail_flag` scale their timeout with the number of mails.
- **Music:** `music_playlist_add` refuses an existing playlist before writing anything; extend it on purpose with `allow_existing: true` (CLI: `--allow-existing`).
- **Music:** `music_playlists` reports unreadable playlists as `skipped_unreadable` instead of failing as a whole.

## [0.13.0] - 2026-12-02

### Added

- **MCP:** the server sends an introduction with the handshake (flow, rules, typical tasks, list of plan operations), and the new `plan_schema` tool plus `macfly plan schema [action]` describe the fields, risk and an example of every plan operation. `SKILL.md` now carries the same reference. Details: [MCP & agents](https://casoon.github.io/macfly/docs/guide/mcp-and-agents/).
- **MCP:** `mail_list` accepts `scan_limit`, and its description now says that only the newest mails of a mailbox are scanned.

### Changed

- **Pages:** the project site uses the current shared theme (0.23.2).


## [0.12.0] - 2026-12-02

### Added

- **MCP:** with `MACFLY_BROKER` or `--broker`, `macfly mcp` forwards every tool call to the running broker, so MCP clients need no macOS Automation rights either. Details: [Broker](https://casoon.github.io/macfly/docs/guide/broker/).

## [0.11.0] - 2026-12-02

### Breaking

- **Plans:** mail operations now carry the mail's subject as a check. `mail_move` and `mail_mark_read` need `expected_subject`; `mail_flag`, `mail_move_batch` and `mail_save_attachments` take `messages` (`local_id` and `subject`) instead of `local_ids`. Plans without the subject are refused with a hint. Details: [Plans & workflows](https://casoon.github.io/macfly/docs/guide/plans-and-workflows/#mail-triage-and-attachments).

### Fixed

- **Mail:** a wrong or invented mail ID could silently move, flag, mark read or save attachments of an unrelated message. The subject check now stops that, and the mail stays untouched.

## [0.10.1] - 2026-12-02

### Fixed

- **Photos:** `photos_import` with `--album` now creates the album under the requested name instead of "Neues Album".

## [0.10.0] - 2026-12-01

### Added

- **Mail:** `mail audit` shows senders by volume, newsletter candidates and old unread mail; `mail attachments` lists mails with attachments and `mail save-attachments` plans saving them as new files. New plan operations `mail_flag`, `mail_move_batch` and `mail_save_attachments`. Details: [Mail](https://casoon.github.io/macfly/apps/mail/).
- **Reminders:** `reminders audit` finds overdue, undated, duplicate and very old items and empty lists; new plan operations `reminders_complete`, `reminders_reschedule` and `reminders_move`. Details: [Reminders](https://casoon.github.io/macfly/apps/reminders/).
- **Calendar:** `calendar conflicts` finds overlaps and back-to-back events; `calendar add` plans an event without attendees (`calendar_create_event`). Details: [Calendar](https://casoon.github.io/macfly/apps/calendar/).
- **Photos:** `photos import --from DIR` reports what an import would do and plans it (`photos_import`, high risk, always needs approval). Details: [Photos](https://casoon.github.io/macfly/apps/photos/).
- **Site:** an Apps page and one page per app in the main navigation; the former use-case page is now the Cookbook. The site and README carry the MacFly logo, favicon, accent colour and a preview image (brand files in `assets/brand/`).
- **CLI:** `macfly broker serve` runs one process with the macOS Automation rights on a private socket; clients use `--broker` or `MACFLY_BROKER` so agents need no rights of their own. Approvals, config and schedules never go through it. Details: [Broker](https://casoon.github.io/macfly/docs/guide/broker/).
- **CLI:** `macfly hygiene audit` lists old and large items and build artifacts in Downloads, Desktop and other allowed folders; `macfly hygiene trash` plans moving items to the Trash. Details: [Workspace hygiene](https://casoon.github.io/macfly/docs/guide/hygiene/).
- **Plans:** `files_trash` moves items below `hygiene.allow_dirs` to the Trash through Finder; it is high risk and always needs approval.

## [0.9.0] - 2026-12-01

### Added

- **CLI:** `macfly index update | search | status | clear` keeps a local full-text index (SQLite FTS5) of notes and mail, so searching bodies is instant. Profile scopes and DLP redaction apply; only redacted text is stored. Details: [Full-text index](https://casoon.github.io/macfly/docs/guide/search-index/).

## [0.8.0] - 2026-12-01

### Added

- **CLI:** `"approval": "touch_id"` in a profile lets `plan approve` confirm with Touch ID instead of typing the code; without Touch ID it falls back to the code. `"approval": "system"` also accepts Apple Watch or the login password, for Macs without Touch ID. Details: [Plans & Workflows](https://casoon.github.io/macfly/docs/guide/plans-and-workflows/#touch-id-approval).

## [0.7.1] - 2026-11-27

### Changed

- **Pages:** everyday examples make it easier to get started with Safari, Notes and Music.

### Fixed

- **Exports:** Calendar and Reminders exports include all matching entries beyond 50.
- **Exports:** Mail export searches the whole selected mailbox and Notes and Contacts exports retain entries with duplicate names.
- **Pages:** corrected security, music and reminder import examples.

## [0.7.0] - 2026-11-27

### Breaking

- **CLI:** `macfly plan approve` applies the plan right after you type the code, so one command replaces approve plus apply; `--no-apply` only approves. Scripts that ran `plan apply` after `plan approve` now find the plan already applied.

### Added

- **CLI:** `macfly config init` asks for language and security level with arrow-key menus (and `--language en|de`); the language is stored as `language` in the config.
- **Config:** `export.allow_dirs` limits where plans may write files; by default only folders below the home folder, never `~/Library`.
- **MCP:** tools `photos_albums`, `photos_list`, `music_playlists`, `music_tracks` and `music_stats` (25 tools in total); exporting and playlist changes go through `plan_create`.
- **Music:** `macfly music playlists` and `macfly music tracks` read Apple Music playlists and tracks; `macfly music add` creates a plan (`music_playlist_add`, risk low) that creates a playlist if needed and adds library tracks by ID. Details: [Apple Music](https://casoon.github.io/macfly/docs/guide/music/).
- **Music:** `macfly music stats` shows listening statistics from the per-track counters (top tracks, artists, albums and genres, most skipped, rediscover, never played); `--csv` writes every track with its counters for spreadsheets. Details: [Listening statistics](https://casoon.github.io/macfly/docs/guide/music/#listening-statistics).
- **Photos:** `macfly photos albums` and `macfly photos list` read albums and photos (title, description, keywords, date, location) from Apple Photos; titles and descriptions pass through the DLP firewall.
- **Photos:** `macfly photos export` creates a plan (`photos_export`, risk medium, so it needs your approval under `balanced`) that exports originals or rendered JPEGs, optionally with an XMP or JSON metadata file per photo and a conversion with the built-in `sips`. Files are never overwritten, and a `.sha256` manifest lands next to them.

### Changed

- **CLI:** the approval view and the result of `plan approve`/`plan apply` are bilingual (English by default; set `"language": "de"` in the config, let `macfly config init` ask, or override with `MACFLY_LANG=de|en`) and show a numbered flow; serial operations are summarised, reviewable content such as mail drafts and note text stays in full, and `--details` adds every detail.
- **CLI:** the menus of `macfly config init` wrap long descriptions on narrow terminals instead of cutting them, and Music listings print as aligned tables (runemark 0.12).
- **Pages:** the project site uses the current shared theme (0.19.0).

## [0.6.0] - 2026-11-25

### Breaking

- **Plans:** under the new default preset `balanced`, low-risk plans (new notes, folders, mail drafts, reminders) are created as `approved` without `macfly plan approve`; `"preset": "strict"` keeps the old behaviour. Details: [Security Presets](https://casoon.github.io/macfly/docs/guide/plans-and-workflows/#security-presets).
- **CLI:** `macfly plan approve` no longer accepts `--confirm-code`; the code is typed at the interactive prompt.

### Added

- **Config:** security presets `strict`, `balanced` (default) and `open` per profile (`"preset"`), chosen once by `macfly config init` or `--preset`.
- **CLI:** `macfly policy` explains in plain language what the active profile may do; `macfly doctor` shows the preset and warns while `open` is active.
- **MCP:** `plan_apply` runs plans that are already approved (by the preset or by you); `plan_approve` stays unavailable over MCP.
- **DLP:** new `password` rule redacts the value after keywords like `Passwort:`, `Kennwort:` or `PIN=` (part of the default `redact` list; existing configs add `"password"` themselves).
- **Plans:** `approved_by` records whether a plan was approved by a preset (`preset:<name>`) or by a human.

### Changed

- **DLP:** `credit_card` also matches card numbers without separators (13–19 digits) and only redacts numbers with a valid Luhn checksum.
- **CLI:** `--no-redact` on `notes read/export` and `mail read/export` only works in an interactive terminal.
- **Skill:** the exported `SKILL.md` tells agents to apply auto-approved plans, hand pending ones to the user, and never fake a terminal or edit MacFly's config and plan files.

### Fixed

- **Mail:** `macfly mail list` and `macfly mail search` no longer time out on large mailboxes (e.g. an iCloud INBOX with ~40,000 messages); messages are now addressed by id and searches read subject and sender in one batch, so both finish in a few seconds.
- **Mail:** `macfly mail read` and `macfly mail export` look a message up by id instead of scanning every mailbox, so a single read takes about a second even in a large iCloud INBOX.
- **Mail:** the default `INBOX` filter also matches localized inboxes such as Exchange's `Posteingang`, so `mail list`, `mail search` and `mail read` no longer skip them.
- **Mail:** `macfly mail overview` reports the unread count of every mailbox instead of 0 for all but the first account's inbox.
- **Plans:** applying `mail_mark_read` and `mail_move` operations finds the message by id as well, so they no longer stall on large mailboxes.

### Security

- **Plans:** the approval code is random instead of derived from the plan hash, and it no longer appears in plan output, JSON, MCP responses or the error for a wrong code.
- **Releases:** macOS binaries carry signed build provenance; verify a download with `gh attestation verify` (see README).

## [0.5.0] - 2026-11-22

### Added
- **Direct macOS binary installer (`install.sh`)** — install prebuilt Apple Silicon and Intel binaries from GitHub Releases with SHA-256 verification and no Cargo/Rust toolchain required.
- **Full-content plan preview & diffs** in `macfly plan inspect` and `macfly plan approve`, showing complete Apple Mail draft bodies, line-by-line Apple Notes additions, and explicit high-risk warnings for Apple Shortcuts.
- **Resumable execution & concurrency lock** — exclusive `.lock` guard against duplicate runs, `partially_applied` status on mid-plan errors, per-operation progress persistence, and `macfly plan apply <id> --resume`.
- **MCP protocol negotiation & tool annotations** — negotiates up to MCP `2026-07-28` (with backwards compatibility to `2024-11-05`) and annotates all 19 tools with `readOnlyHint`, `destructiveHint`, `idempotentHint`, and `openWorldHint`.

### Changed
- **Strict TTY approval guard:** `macfly plan approve` now requires an interactive terminal even when `--confirm-code` is passed, closing non-interactive self-approval paths.
- **Shortcut risk classification:** `shortcuts.run` operations are now classified as `high` risk and `irreversible`.

## [0.4.0] - 2026-11-22

### Added
- Cross-app **Context Packs** (`macfly context daily-brief`, `person`, `meeting-prep`, `weekly-review`) correlating Apple Notes, Mail, Contacts, Calendar, and Reminders in one command and over MCP.
- **Typst & Markdown Dossier Export** (`macfly report person`, `daily-brief`, `weekly-review`) ready for `typst compile` and `renderreport`.
- **Agent Skill Export** (`macfly skill export`) generating a ready-to-use `SKILL.md` for Claude Code, Codex, Cursor, and Gemini CLI.
- **Local `launchd` Schedules** (`macfly schedule add`, `list`, `remove`) for recurring macOS routines without external servers.

### Fixed
- Eliminated a blocking JXA `signature.content()` call in `mail_overview.js`, reducing `macfly mail overview` from >25 s to ~0.5 s and `macfly mail signatures` to ~0.24 s.

## [0.3.0] - 2026-11-22

### Added
- **Multi-format two-way migrations** for Apple Notes and Reminders supporting `.md`, `.txt`, `.html`, `.json`, `.jsonl`, and RFC-4180 `.csv` (Obsidian, Notion, Evernote, Todoist).
- **Contacts, Calendar, Reminders & Safari adapters** including `contacts audit`, `contacts export`, `calendar export`, `reminders export/import`, and `safari tabs` / `safari capture`.
- **Apple Mail export** (`macfly mail export`) writing clean Markdown archives with YAML frontmatter and thread metadata.

## [0.2.0] - 2026-11-22

### Added
- **Apple Shortcuts adapter** (`macfly shortcuts list`, `run`) guarded by an explicit `shortcuts.allow` profile allowlist.
- **Note Fidelity Guard** protecting Apple Notes containing attachments, tables, checklists, or `applenotes://` links during automated reorganizations.
- **Notes hygiene audit** (`macfly notes audit`) identifying empty folders, single-note folders, and duplicate titles.

## [0.1.0] - 2026-11-22

### Added
- Pure Rust core (`macfly-core`, `macfly-adapters`, `macfly`) with static, `stdin`-only JXA/AppleScript edge.
- Read-side **Data Loss Prevention (DLP)** firewall redacting private keys, API keys, IBANs, credit cards, and OTP codes.
- Transactional **`Plan → Inspect → Approve → Apply`** engine with canonical SHA-256 plan hashing, interactive TTY approval, and JSONL audit journal.
- Built-in **`stdio` MCP server** (`macfly mcp`) exposing read and `plan_create`/`plan_inspect` tools only.
- Terminal UI powered by `runemark`.
