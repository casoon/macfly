# Changelog

All notable changes to MacFly are documented in this file.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

### Added

- **Docs:** the project page has a German start page at `/de/` with a language switch in the header; docs, cookbook and app pages stay English. The page theme is updated to 0.23.0.
- **Mail:** sorting rules in the profile (`mail.rules`: sender, subject, age, read state → target mailbox). `subject_excludes` keeps mails that need attention in place. `macfly mail rules check` counts the hits, `macfly mail rules plan` creates a `mail_move_batch` plan for approval, and `macfly schedule install --task mail-triage` runs the rules daily. Nothing moves without approval unless you trust the rule set once with `macfly mail rules trust` (terminal only, hash-bound, capped at `--max-mails`, revoke with `--revoke`); then `macfly mail rules run` and the daily `mail-triage` job apply the plans themselves. Details: [Plans & workflows](https://casoon.github.io/macfly/docs/guide/plans-and-workflows/#sorting-rules).
- **Mail:** `mail.protect_senders` and `mail.protect_subjects` keep matching mails out of every sorting rule (reported by `mail rules check`), and the rule criterion `list_unsubscribe` matches newsletters by their `List-Unsubscribe` header. Details: [Plans & workflows](https://casoon.github.io/macfly/docs/guide/plans-and-workflows/#sorting-rules).
- **CLI:** `macfly mail rules init --template` prints a starter rule (notifications, newsletters, archive-old) and `macfly mail rules add` appends rules to the config after a terminal confirmation and a backup.
- **Mail:** `macfly mail rules trust` accepts Touch ID (or the macOS dialog) instead of the typed code when the profile's `approval` is `touch_id` or `system`; the code remains the fallback. It still needs a terminal.
- **Mail:** `macfly mail rules run` prints a short summary (moved mails per target folder, protected and skipped counts, plan id), writes it to the audit journal, and with `--notify` sends a macOS notification with counts and folder names only. The `mail-triage` schedule passes `--notify`.
- **Mail:** `macfly mail rules undo [--plan <id>]` creates a normal `mail_move_batch` plan that moves the mails of the last (or given) rules run back. It needs the usual approval; trusted auto-approval never applies to it.
- **Plans:** the new `mail_create_mailbox` operation creates a mail folder in an account (low risk, runs without approval at the default level; an existing folder is left alone).
- **Docs:** new guide [Tidying a Mail Inbox](https://casoon.github.io/macfly/docs/guide/cleaning-up-mail/) with demo rules, the review/trust/schedule workflow and an agent prompt.
- **Mail:** `mail_move_batch` runs in blocks of 10 mails with a timeout per block, so large moves no longer time out as a whole in big mailboxes; a failing block reports how many mails were moved before it.
- **Mail:** `mail_move_batch` and `mail_flag` scale their timeout with the number of mails, so large batches no longer stop halfway at the 45-second default.
- **CLI:** `macfly mail list` and `macfly mail search` accept `--scan-limit` to check more than the newest 150 (list) or 250 (search) mails of a mailbox.
- **Mail:** the rules scan reads whole property columns (subject, sender, read state, flag, date) in one Apple Event each instead of five events per mail, so scanning thousands of mails of a 40,000-mail INBOX takes seconds. Message IDs and `List-Unsubscribe` headers are fetched one by one only for mails that can match a rule.
- **Mail:** new `mail.pacing` settings (`enabled`, `max_load_per_core`, `max_probe_secs`, `max_wait_secs`, `pause_between_blocks_secs`). Before every rules scan and every block of 10 moves macfly waits until the Mac and Mail are responsive and pauses between blocks; if Mail stays busy it stops with "Mail busy, try again later" and exit code 0, so scheduled runs do not fail. Details: [Plans & workflows](https://casoon.github.io/macfly/docs/guide/plans-and-workflows/#sorting-rules).
- **CLI:** `mail rules check/plan/run` and `plan apply` show progress on stderr: a bar with block x/y and mails moved/total plus a status line (working / paused: Mac busy) on a terminal, plain lines otherwise and with `--format json` or `agent`.
- **Docs:** the guide [Tidying a Mail Inbox](https://casoon.github.io/macfly/docs/guide/cleaning-up-mail/) has a section on large mailboxes (why Mail is slow, pacing, sender rules first, then an age rule).

### Changed

- **Mail:** the default `--scan-limit` of `mail rules check/plan/run` is 5000 (was 500).
- **Music:** `music_playlist_add` no longer writes into a playlist that already exists. It fails before anything is written and names the existing track count; extend deliberately with `allow_existing: true` (CLI: `macfly music add --allow-existing`). The plan preview shows which mode applies.
- **Music:** `music_playlists` no longer fails as a whole when a single playlist cannot be read; it reports the number as `skipped_unreadable`.

## [0.13.0] - 2026-12-02

### Added

- **MCP:** the server sends an introduction with the handshake (flow, rules, typical tasks, list of plan operations), and the new `plan_schema` tool plus `macfly plan schema [action]` describe the fields, risk and an example of every plan operation. `SKILL.md` now carries the same reference. Details: [MCP & agents](https://casoon.github.io/macfly/docs/guide/mcp-and-agents/).
- **MCP:** `mail_list` accepts `scan_limit`, and its description now says that only the newest mails of a mailbox are scanned.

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
