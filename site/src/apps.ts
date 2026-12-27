/** One entry per app: the page `/apps/<slug>/` and its card on the overview are built from this. */
export interface AppPlanOp {
  action: string;
  risk: 'Low' | 'Medium' | 'High';
  text: string;
}

export interface AppEntry {
  slug: string;
  name: string;
  /** One sentence for the overview card and the page lead. */
  summary: string;
  /** What macFly reads, in plain words. */
  reads: string[];
  /** Changes: always plans that need the security preset or your approval. */
  plans: AppPlanOp[];
  /** Commands to copy. */
  commands: string;
  /** Honest limits. */
  limits: string[];
  docs: { label: string; href: string }[];
}

export const apps: AppEntry[] = [
  {
    slug: 'notes',
    name: 'Notes',
    summary:
      'Search, read, export and tidy up Apple Notes without losing attachments, tables or links.',
    reads: [
      'Accounts and the folder tree with live paths',
      'A clean-up audit: empty folders, folders with one note, duplicate titles, the oldest notes',
      'Search by title and a full read of one note (checked for formatting that would be lost)',
      'Full-text search in the bodies through the local search index',
    ],
    plans: [
      { action: 'notes_create', risk: 'Low', text: 'Create a note in a folder' },
      { action: 'notes_create_folder', risk: 'Low', text: 'Create a folder' },
      { action: 'notes_append', risk: 'Medium', text: 'Append text to a note (revision-checked)' },
      { action: 'notes_move', risk: 'Medium', text: 'Move a note to another folder, losslessly' },
      { action: 'notes_move_folder_contents', risk: 'Medium', text: 'Move everything in a folder' },
      { action: 'notes_delete_empty_folder', risk: 'Medium', text: 'Remove a folder, only if it is empty' },
    ],
    commands: `macfly notes overview
macfly notes audit
macfly notes search "invoice"
macfly notes read <note-id>
macfly notes export --output ./notes-md
macfly notes import --input ./ideas.md --folder "00 · Inbox"
macfly index search "tax 2026" --source notes`,
    limits: [
      'Password-protected notes are skipped by default.',
      'Folders you list in `deny_folders` are never read or listed.',
      'Moving keeps the native note, so attachments, tables, checklists and `applenotes://` links survive.',
    ],
    docs: [
      { label: 'Clean up your notes', href: '../../docs/guide/cleaning-up-notes/' },
      { label: 'Migrations', href: '../../docs/guide/migrations/' },
    ],
  },
  {
    slug: 'mail',
    name: 'Mail',
    summary:
      'Triage the inbox, find attachments, save them, and prepare drafts. Nothing is ever sent.',
    reads: [
      'An overview with unread counts per mailbox, and your signatures',
      'List, search and a quote-trimmed read of a message, marked as untrusted external content',
      'An audit: senders by volume, newsletter candidates, old unread mail',
      'Mails with attachments (names, sizes and types only)',
    ],
    plans: [
      { action: 'mail_create_draft', risk: 'Low', text: 'Create a draft with your Apple Mail signature, never sends' },
      { action: 'mail_mark_read', risk: 'Low', text: 'Mark a message read or unread' },
      { action: 'mail_flag', risk: 'Low', text: 'Flag or unflag several messages' },
      { action: 'mail_move', risk: 'Medium', text: 'Move one message to another mailbox' },
      { action: 'mail_move_batch', risk: 'Medium', text: 'Move many messages in one operation' },
      { action: 'mail_save_attachments', risk: 'Medium', text: 'Save attachments as new files, never overwriting' },
    ],
    commands: `macfly mail overview
macfly mail audit --days 30
macfly mail search "contract"
macfly mail read <local-id>
macfly mail attachments --from billing --ext pdf --since 2026-01-01
macfly mail save-attachments --account iCloud --to ~/Documents/Invoices <local-id>
macfly index search "invoice" --source mail`,
    limits: [
      'Mails are only ever saved as drafts; macFly cannot send.',
      'Attachments are not scanned for content, only their metadata is shown.',
      'Saved attachments go to folders allowed by `export.allow_dirs`; the journal records a SHA-256 for each file.',
      'Every mail in a plan is named by ID and subject. If the subject does not match the ID, the mail is left alone and reported, so a wrong ID cannot hit another message.',
      'Mail text passes the DLP filter: keys, IBANs, card numbers and codes are redacted.',
    ],
    docs: [
      { label: 'Plans & workflows', href: '../../docs/guide/plans-and-workflows/' },
      { label: 'Full-text index', href: '../../docs/guide/search-index/' },
    ],
  },
  {
    slug: 'calendar',
    name: 'Calendar',
    summary: 'See what is coming, find clashes and tight days, and add or change events without invitations.',
    reads: [
      'Upcoming events for the next days, across calendars, including recurring ones',
      'Overlaps and back-to-back events with less than 15 minutes between them',
      'Context packs such as `meeting-prep` and `weekly-review` combine events with notes, mail and reminders',
    ],
    plans: [
      {
        action: 'calendar_create_event',
        risk: 'Low',
        text: 'Create an event with alerts, all-day dates or recurrence. No attendees, so no invitations go out.',
      },
      {
        action: 'calendar_update_event',
        risk: 'Medium',
        text: 'Change time, text or alerts of an event without attendees',
      },
      {
        action: 'calendar_delete_event',
        risk: 'High',
        text: 'Delete an event without attendees; always needs your approval',
      },
    ],
    commands: `macfly calendar events --days 7
macfly calendar conflicts --days 14
macfly calendar add --title "Focus: proposal" --start 2026-12-03T14:00 --end 2026-12-03T16:00
macfly calendar add --title "Deadline" --date 2027-03-01 --all-day --alert 2w --alert 1d
macfly context meeting-prep --query "Kickoff"
macfly context weekly-review`,
    limits: [
      'Recurring events change only as a whole series, never a single occurrence.',
      'Events with other people are out of scope on purpose, because they would send messages.',
      'Times are local, written as `YYYY-MM-DDTHH:MM`.',
    ],
    docs: [{ label: 'Plans & workflows', href: '../../docs/guide/plans-and-workflows/' }],
  },
  {
    slug: 'reminders',
    name: 'Reminders',
    summary: 'Find what piled up and fix it in one reviewed plan: complete, reschedule, or move.',
    reads: [
      'Open reminders, overdue ones first',
      'An audit: overdue, without a due date, duplicate titles, very old open items, empty lists',
    ],
    plans: [
      { action: 'reminders_create', risk: 'Low', text: 'Create a reminder with due date, notification, priority or flag' },
      { action: 'reminders_complete', risk: 'Low', text: 'Complete reminders, or reopen them' },
      { action: 'reminders_reschedule', risk: 'Low', text: 'Set a new due date' },
      { action: 'reminders_move', risk: 'Medium', text: 'Move reminders to another list' },
    ],
    commands: `macfly reminders list --overdue
macfly reminders audit --older-than-days 180
macfly reminders export --output ./todo.md
macfly reminders import --input ./tasks.md --list "Inbox"`,
    limits: [
      'Reminders are never deleted.',
      'Each reference carries its title, and the plan skips an item whose title has changed since the audit.',
      'A reminder gets a new ID when it moves to another list, so run the audit again before planning further changes to it.',
    ],
    docs: [
      { label: 'Plans & workflows', href: '../../docs/guide/plans-and-workflows/' },
      { label: 'Migrations', href: '../../docs/guide/migrations/' },
    ],
  },
  {
    slug: 'contacts',
    name: 'Contacts',
    summary: 'Search quickly, find duplicates and empty cards, and export contact sheets.',
    reads: [
      'Fast search by name, company, email or phone',
      'An audit: duplicate names, duplicate emails, contacts without email or phone',
    ],
    plans: [],
    commands: `macfly contacts search "Acme"
macfly contacts audit
macfly contacts export --output ./contacts-md`,
    limits: [
      'Read-only: macFly does not change contacts.',
      'Contact data passes the DLP filter before it is shown.',
    ],
    docs: [{ label: 'Security model', href: '../../docs/architecture/security-model/' }],
  },
  {
    slug: 'safari',
    name: 'Safari',
    summary: 'Turn a pile of open tabs into a note or a Markdown list.',
    reads: ['Open tabs with title and address, across windows'],
    plans: [
      { action: 'notes_create', risk: 'Low', text: 'Collect the tabs in one note (through `safari to-note`)' },
    ],
    commands: `macfly safari tabs
macfly safari export --output ./tabs.md
macfly safari to-note --folder "00 · Inbox"`,
    limits: ['Tabs are read, never closed or reordered.', 'Page contents are not read.'],
    docs: [{ label: 'Migrations', href: '../../docs/guide/migrations/' }],
  },
  {
    slug: 'photos',
    name: 'Photos',
    summary: 'Export originals with metadata, and import folders, with a report before you approve.',
    reads: [
      'Albums with counts, and photos or videos with metadata, newest first',
      'Before an import: file counts and types, how many have an embedded capture date, and sidecars',
    ],
    plans: [
      {
        action: 'photos_export',
        risk: 'Medium',
        text: 'Export originals or rendered JPEGs, optionally with XMP/JSON metadata and a SHA-256 manifest',
      },
      {
        action: 'photos_import',
        risk: 'High',
        text: 'Import the pictures of a folder into Photos, optionally into an album. Always needs approval.',
      },
    ],
    commands: `macfly photos albums
macfly photos list --album "Receipts"
macfly photos export --album "Receipts" --to ~/Pictures/Export --originals --sidecar xmp
macfly photos import --from ~/Pictures/Lightroom-Export --album "Archive" --recursive`,
    limits: [
      'An import cannot be undone from macFly; only Photos\' Recently Deleted helps.',
      'Without a capture date in the file, Photos uses the file date. The report warns before you approve.',
      'Lightroom catalogs are not read. Export from Lightroom with metadata, then import the folder.',
      'Photos checks duplicates itself, and iCloud syncs afterwards; macFly uploads nothing.',
      'Source and target folders follow `export.allow_dirs`.',
    ],
    docs: [{ label: 'Plans & workflows', href: '../../docs/guide/plans-and-workflows/' }],
  },
  {
    slug: 'music',
    name: 'Music',
    summary: 'See what you actually listen to, and build playlists from the result.',
    reads: [
      'Playlists and tracks with their persistent IDs',
      'Listening statistics from the play counters: top tracks, artists, albums, genres, most skipped, not heard for years, never played',
    ],
    plans: [
      { action: 'music_playlist_add', risk: 'Low', text: 'Create a playlist if needed and add tracks by ID' },
    ],
    commands: `macfly music playlists
macfly music stats --top 10 --csv ./music.csv
macfly music add --playlist "Rediscovered" <track-id> <track-id>`,
    limits: [
      'The numbers come from play counters, not from a timestamped history.',
      'Plays on other devices or in the streaming catalog may not be counted.',
    ],
    docs: [{ label: 'Apple Music guide', href: '../../docs/guide/music/' }],
  },
  {
    slug: 'shortcuts',
    name: 'Shortcuts',
    summary: 'Run your own macOS shortcuts, but only the ones you allowed, and only after approval.',
    reads: ['Your shortcuts and whether each one is on the allowlist'],
    plans: [
      { action: 'shortcuts_run', risk: 'High', text: 'Run an allowed shortcut, optionally with input' },
    ],
    commands: `macfly shortcuts list`,
    limits: [
      'A shortcut can do anything, so this is the highest risk level and always needs your approval.',
      'The allowlist is empty by default: nothing runs until you add it to `shortcuts.allow`.',
    ],
    docs: [{ label: 'Shortcuts guide', href: '../../docs/guide/shortcuts/' }],
  },
  {
    slug: 'files',
    name: 'Files',
    summary: 'Clean up Downloads, Desktop and old build folders. Everything goes to the Trash.',
    reads: [
      'Items unused for a long time, and items above a size',
      'Build artifacts next to their project files: `node_modules`, Cargo `target`, Swift `.build`, Python environments',
    ],
    plans: [
      {
        action: 'files_trash',
        risk: 'High',
        text: 'Move items to the Trash through Finder. Always needs approval; Put Back restores them.',
      },
    ],
    commands: `macfly hygiene audit
macfly hygiene audit --dir ~/GitHub --older-than-days 180
macfly hygiene trash ~/Downloads/old.dmg --label "old installers"`,
    limits: [
      'Only below the folders in `hygiene.allow_dirs` (default: Downloads and Desktop), never the folder itself.',
      'Nothing is deleted, and symlinks that point out of an allowed folder are refused.',
    ],
    docs: [{ label: 'Workspace hygiene', href: '../../docs/guide/hygiene/' }],
  },
];
