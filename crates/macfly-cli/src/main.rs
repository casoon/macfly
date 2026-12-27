mod broker;
mod mcp;
mod progress;
mod ui;

use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::path::PathBuf;
use std::process::{Command, ExitCode};

use clap::{Parser, Subcommand, ValueEnum};
use macfly_adapters::calendar::{CalendarAdapter, RemindersAdapter};
use macfly_adapters::contacts::ContactsAdapter;
use macfly_adapters::context::{
    build_daily_brief, build_meeting_prep, build_person_context, build_weekly_review,
};
use macfly_adapters::executor::{apply_approved_plan_with_progress, move_totals};
use macfly_adapters::hygiene::HygieneAdapter;
use macfly_adapters::index::{SearchIndex, index_path};
use macfly_adapters::mail::AttachmentQuery;
use macfly_adapters::mail::{ListMailQuery, MailAdapter, ScanOptions, require_readable};
use macfly_adapters::mail_rules;
use macfly_adapters::music::MusicAdapter;
use macfly_adapters::notes::{ListNotesQuery, NotesAdapter};
use macfly_adapters::photos::PhotosAdapter;
use macfly_adapters::safari::SafariAdapter;
use macfly_adapters::shortcuts::ShortcutsAdapter;
use macfly_adapters::touch_id::{self, TouchIdResult};
use macfly_core::calendar::{EventAlert, NewEvent, NewReminder, is_local_iso};
use macfly_core::config::{ApprovalMethod, Config, Preset, ProfileConfig, data_dir};
use macfly_core::error::MacflyError;
use macfly_core::import::{
    is_supported_note_file, is_supported_reminder_file, parse_notes_from_str,
    parse_reminders_from_str,
};
use macfly_core::journal::{AuditJournal, JournalEntry};
use macfly_core::mail_trust;
use macfly_core::mail_undo;
use macfly_core::plan::{
    ACTION_RISKS, ImageFormat, MailRef, PhotoConvert, PlanOperation, PlanProposal, PlanStatus,
    PlanStore, SidecarFormat, StoredPlan, preset_allows,
};
use macfly_core::plan_text::Lang;
use macfly_core::report_export::{
    daily_brief_to_typst, person_context_to_markdown, person_context_to_typst,
    weekly_review_to_typst,
};
use macfly_core::schedule::{
    job_label, launch_agents_dir, list_installed_jobs, render_launchd_plist,
};
use macfly_core::skill::{export_skill_file, render_agent_skill_markdown};
use progress::CliProgress;
use runemark::{ColorMode, Verdict};
use serde::Serialize;

#[derive(Parser)]
#[command(
    name = "macfly",
    version,
    about = "MacFly — sichere, schnelle macOS-Automation & Data Firewall in Rust"
)]
struct Cli {
    /// Ausgabeformat (pretty für Terminal, json für Skripte, agent kompakt für KI)
    #[arg(long, global = true, default_value = "pretty")]
    format: OutputFormat,

    /// Farbausgabe im Pretty-Modus (auto respektiert TTY & NO_COLOR)
    #[arg(long, global = true, default_value = "auto")]
    color: ColorFlag,

    /// Profilname aus der Config (Default: `default_profile` aus config.json)
    #[arg(long, global = true)]
    profile: Option<String>,

    /// Alternativer Pfad zur config.json
    #[arg(long, global = true)]
    config: Option<PathBuf>,

    /// Befehl über den laufenden Broker ausführen (`macfly broker serve`; auch via MACFLY_BROKER)
    #[arg(long, global = true)]
    broker: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ColorFlag {
    Auto,
    Always,
    Never,
}

impl From<ColorFlag> for ColorMode {
    fn from(value: ColorFlag) -> Self {
        match value {
            ColorFlag::Auto => ColorMode::Auto,
            ColorFlag::Always => ColorMode::Always,
            ColorFlag::Never => ColorMode::Never,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum OutputFormat {
    Pretty,
    Json,
    Agent,
}

#[derive(Subcommand)]
enum Commands {
    /// Prüft macOS-Umgebung, Config und Zugriffsrechte für Notes & Mail
    Doctor,
    /// Zentrale Konfiguration verwalten (Single Point of Truth)
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },
    /// Apple Notes einsehen, auditieren und durchsuchen
    Notes {
        #[command(subcommand)]
        action: NotesAction,
    },
    /// Apple Mail einsehen, durchsuchen und Signaturen auslesen
    Mail {
        #[command(subcommand)]
        action: MailAction,
    },
    /// Apple Calendar Termine lesen
    Calendar {
        #[command(subcommand)]
        action: CalendarAction,
    },
    /// Apple Reminders offene Aufgaben lesen
    Reminders {
        #[command(subcommand)]
        action: RemindersAction,
    },
    /// Apple Music: Playlists und Titel lesen, Playlists per Plan anlegen/befüllen
    Music {
        #[command(subcommand)]
        action: MusicAction,
    },
    /// Broker: Befehle für Agenten über einen privaten Socket ausführen, ohne dass der Agent macOS-Rechte braucht
    Broker {
        #[command(subcommand)]
        action: BrokerAction,
    },
    /// Workspace-Hygiene: Downloads, Schreibtisch und Build-Artefakte prüfen, Aufräumen nur per Papierkorb-Plan
    Hygiene {
        #[command(subcommand)]
        action: HygieneAction,
    },
    /// Lokaler Volltextindex (SQLite FTS5) über Notizen und Mails
    Index {
        #[command(subcommand)]
        action: IndexAction,
    },
    /// Apple Shortcuts (Kurzbefehle) einsehen (Ausführung nur über allowlist-geprüften Plan)
    Shortcuts {
        #[command(subcommand)]
        action: ShortcutsAction,
    },
    /// Apple Contacts (Kontakte) durchsuchen, auditieren und exportieren
    Contacts {
        #[command(subcommand)]
        action: ContactsAction,
    },
    /// Apple Safari offene Tabs auslesen, als Markdown exportieren oder nach Apple Notes migrieren
    Safari {
        #[command(subcommand)]
        action: SafariAction,
    },
    /// Apple Photos: Alben und Fotos auflisten, Export (Originale, Metadaten, Umwandlung) per Plan
    Photos {
        #[command(subcommand)]
        action: PhotosAction,
    },
    /// Transaktionale Änderungspläne (Plan → Inspect → Approve → Apply)
    Plan {
        #[command(subcommand)]
        action: PlanAction,
    },
    /// Anwendungsübergreifende Context Packs (Daily Brief, 360° Person, Meeting Prep, Weekly Review)
    Context {
        #[command(subcommand)]
        action: ContextAction,
    },
    /// Druckfertige Dossiers & Reports (Typst / renderreport / PDF / Markdown)
    Report {
        #[command(subcommand)]
        action: ReportAction,
    },
    /// Agent-Skill (SKILL.md) für Claude Code, Codex, Cursor oder lokale Agenten ausgeben
    Skill {
        #[command(subcommand)]
        action: SkillAction,
    },
    /// Zeitgesteuerte lokale Routinen über macOS launchd (LaunchAgents) verwalten
    Schedule {
        #[command(subcommand)]
        action: ScheduleAction,
    },
    /// Zeigt in Klartext, was das aktive Profil darf (Sicherheitsstufe, Freigaben, Sperren, DLP)
    Policy,
    /// Audit-Journal ausgeführter Änderungspläne anzeigen
    History {
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Startet den lokalen MCP-Server über stdio (Read, Plan-Create/Inspect, Apply freigegebener Pläne)
    Mcp,
}

#[derive(Subcommand)]
enum ConfigAction {
    /// Legt eine Standard-config.json an (~/.config/macfly/config.json)
    Init {
        #[arg(long)]
        force: bool,
        /// Sicherheitsstufe: strict, balanced (Standard) oder open. Ohne Angabe wird im Terminal gefragt.
        #[arg(long, value_parser = ["strict", "balanced", "open"])]
        preset: Option<String>,
        /// Sprache der Ausgaben: en (Standard) oder de. Ohne Angabe wird im Terminal gefragt.
        #[arg(long, value_parser = ["en", "de"])]
        language: Option<String>,
    },
    /// Zeigt den Pfad der aktiven Konfigurationsdatei
    Path,
    /// Zeigt die aktuell geladene Konfiguration als JSON
    Show,
}

#[derive(Subcommand)]
enum NotesAction {
    /// Kompakte Übersicht aller Accounts & Ordner (inkl. Hierarchiepfad)
    Overview,
    /// Aufräum-Audit: leere Ordner, 1-Notiz-Ordner, Duplikat-Titel, älteste Notizen
    Audit {
        /// Zeigt alle Einträge statt kompakter Vorschau
        #[arg(long)]
        details: bool,
    },
    /// Listet Notizen (Metadaten, sortiert nach letzter Änderung)
    List {
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        account: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Sucht Notizen nach Titel (case-insensitive)
    Search {
        query: String,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        account: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Liest eine einzelne Notiz inkl. Fidelity-Guard und DLP-Redaction
    Read {
        id: String,
        #[arg(long)]
        raw_html: bool,
        #[arg(long)]
        no_redact: bool,
    },
    /// Exportiert Notizen als Markdown-Dateien (inkl. YAML-Frontmatter) in ein Verzeichnis
    Export {
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        account: Option<String>,
        #[arg(long, default_value_t = 100)]
        limit: usize,
        #[arg(long)]
        no_redact: bool,
    },
    /// Importiert Dateien (.md, .txt, .html, .json, .jsonl, .csv) oder ein Verzeichnis als geprüften Änderungsplan nach Apple Notes
    Import {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        folder: String,
        #[arg(long)]
        account: Option<String>,
        /// Unterordner rekursiv durchsuchen
        #[arg(long)]
        recursive: bool,
    },
}

/// Standard für `--scan-limit` der Regelbefehle: Der Scan liest ganze Spalten statt einzelner Mails,
/// deshalb darf er viele Mails je Postfach prüfen.
const DEFAULT_RULES_SCAN_LIMIT: usize = 5000;

#[derive(Subcommand)]
enum MailRulesAction {
    /// Gibt eine Startregel-Vorlage als JSON aus (schreibt nichts)
    Init {
        /// notifications, newsletters oder archive-old
        #[arg(long, value_parser = clap::builder::PossibleValuesParser::new(mail_rules::TEMPLATES))]
        template: String,
        /// Mail-Konto, auf das die Regel zielt
        #[arg(long)]
        account: String,
        /// Zielpostfach (Standard je Vorlage)
        #[arg(long)]
        target: Option<String>,
    },
    /// Hängt Regeln aus einer JSON-Datei an die Profil-Config an (nur nach Bestätigung im Terminal)
    Add {
        /// JSON-Datei mit einer Regel-Liste (z. B. aus `rules init`)
        #[arg(long, conflicts_with = "stdin", required_unless_present = "stdin")]
        file: Option<PathBuf>,
        /// Regel-JSON von stdin lesen (Bestätigung kommt weiter vom Terminal)
        #[arg(long)]
        stdin: bool,
    },
    /// Trockenlauf: zeigt je Regel die Trefferzahl, ändert nichts
    Check {
        /// Wie viele der neuesten Mails je Postfach geprüft werden
        #[arg(long, default_value_t = DEFAULT_RULES_SCAN_LIMIT)]
        scan_limit: usize,
    },
    /// Vertraut dem aktuellen Regelsatz (nur im Terminal): `run` darf dann Verschiebepläne selbst freigeben
    Trust {
        /// Obergrenze: so viele Mails darf ein automatisch freigegebener Plan höchstens verschieben
        #[arg(long, default_value_t = macfly_core::mail_trust::DEFAULT_MAX_MAILS)]
        max_mails: usize,
        /// Vertrauen entziehen (danach braucht jeder Plan wieder deine Freigabe)
        #[arg(long)]
        revoke: bool,
    },
    /// Wie `plan`, führt den Plan aber sofort aus, wenn dem Regelsatz vertraut wird (für geplante Aufgaben)
    Run {
        /// Wie viele der neuesten Mails je Postfach geprüft werden
        #[arg(long, default_value_t = DEFAULT_RULES_SCAN_LIMIT)]
        scan_limit: usize,
        /// Wie lange ein nicht automatisch freigegebener Plan bereitliegt (Tage)
        #[arg(long, default_value_t = 7)]
        ttl_days: u64,
        /// Ergebnis als macOS-Mitteilung melden (für geplante Aufgaben; nur Anzahlen und Ordnernamen)
        #[arg(long)]
        notify: bool,
    },
    /// Legt einen Plan an, der die Verschiebungen des letzten (oder angegebenen) Regel-Laufs zurückverschiebt (Freigabe: `macfly plan approve`)
    Undo {
        /// Plan-ID des Regel-Laufs (Standard: der letzte ausgeführte)
        #[arg(long)]
        plan: Option<String>,
        /// Wie viele der neuesten Mails je Zielpostfach nach den verschobenen Mails durchsucht werden
        #[arg(long, default_value_t = 1000)]
        scan_limit: usize,
        /// Wie lange der Plan zur Freigabe bereitliegt (Tage)
        #[arg(long, default_value_t = 7)]
        ttl_days: u64,
    },
    /// Legt aus den Treffern einen Verschiebeplan an (Freigabe: `macfly plan approve`)
    Plan {
        /// Wie viele der neuesten Mails je Postfach geprüft werden
        #[arg(long, default_value_t = DEFAULT_RULES_SCAN_LIMIT)]
        scan_limit: usize,
        /// Wie lange der Plan zur Freigabe bereitliegt (Tage)
        #[arg(long, default_value_t = 7)]
        ttl_days: u64,
    },
}

#[derive(Subcommand)]
enum MailAction {
    /// Übersicht über Accounts, Postfächer (Ungelesen) und Apple-Mail-Signaturen
    Overview,
    /// Postfach-Audit (nur lesend): Absender nach Volumen, Newsletter-Kandidaten, alte ungelesene Mails
    Audit {
        #[arg(long)]
        account: Option<String>,
        #[arg(long, default_value = "INBOX")]
        mailbox: String,
        /// Ab wie vielen Tagen eine ungelesene Mail als alt gilt
        #[arg(long, default_value_t = 30)]
        days: u64,
        /// Wie viele der neuesten Mails geprüft werden
        #[arg(long, default_value_t = 500)]
        scan: usize,
    },
    /// Mails mit Anhängen auflisten (nur Metadaten)
    Attachments {
        #[arg(long)]
        account: Option<String>,
        #[arg(long, default_value = "INBOX")]
        mailbox: String,
        /// Absender enthält (ohne Groß-/Kleinschreibung)
        #[arg(long)]
        from: Option<String>,
        /// Nur Mails ab diesem Datum (JJJJ-MM-TT)
        #[arg(long)]
        since: Option<String>,
        /// Nur diese Endungen, z. B. `--ext pdf`
        #[arg(long)]
        ext: Vec<String>,
        #[arg(long, default_value_t = 50)]
        limit: usize,
        #[arg(long, default_value_t = 200)]
        scan: usize,
    },
    /// Erstellt einen Plan (`mail_save_attachments`): Anhänge der Mails als neue Dateien speichern
    SaveAttachments {
        #[arg(long)]
        account: String,
        #[arg(long, default_value = "INBOX")]
        mailbox: String,
        /// Zielordner
        #[arg(long)]
        to: String,
        #[arg(long)]
        ext: Vec<String>,
        /// Mail-IDs (`local_id` aus `mail attachments`)
        #[arg(required = true)]
        local_ids: Vec<String>,
    },
    /// Zeigt die direkt in Apple Mail gepflegten Signaturen/Footer
    Signatures,
    /// Sortierregeln aus `mail.rules` des Profils anwenden (verschiebt nie selbst, nur per Plan)
    Rules {
        #[command(subcommand)]
        action: MailRulesAction,
    },
    /// Listet E-Mails (Default: INBOX)
    List {
        #[arg(long)]
        account: Option<String>,
        #[arg(long, default_value = "INBOX")]
        mailbox: String,
        #[arg(long)]
        unread: bool,
        #[arg(long, default_value_t = 25)]
        limit: usize,
        /// Wie viele der neuesten Mails des Postfachs geprüft werden
        #[arg(long, default_value_t = 150)]
        scan_limit: usize,
    },
    /// Sucht E-Mails nach Betreff oder Absender
    Search {
        query: String,
        #[arg(long)]
        account: Option<String>,
        #[arg(long, default_value = "INBOX")]
        mailbox: String,
        #[arg(long, default_value_t = 25)]
        limit: usize,
        /// Wie viele der neuesten Mails des Postfachs geprüft werden
        #[arg(long, default_value_t = 250)]
        scan_limit: usize,
    },
    /// Liest eine einzelne E-Mail per local_id (DLP-redaktiert & untrusted-markiert)
    Read {
        local_id: String,
        #[arg(long)]
        account: Option<String>,
        #[arg(long)]
        mailbox: Option<String>,
        #[arg(long)]
        no_redact: bool,
    },
    /// Exportiert E-Mails als Markdown-Dateien (inkl. YAML-Frontmatter) in ein Verzeichnis
    Export {
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        account: Option<String>,
        #[arg(long, default_value = "INBOX")]
        mailbox: String,
        #[arg(long)]
        query: Option<String>,
        #[arg(long)]
        unread: bool,
        #[arg(long, default_value_t = 25)]
        limit: usize,
        #[arg(long)]
        no_redact: bool,
    },
}

#[derive(Subcommand)]
enum CalendarAction {
    /// Überschneidungen und Termine ohne Puffer (nur lesend)
    Conflicts {
        #[arg(long, default_value_t = 7)]
        days: u32,
    },
    /// Kalender mit Schreibrecht; `*` markiert das Ziel ohne `--calendar`
    List,
    /// Erstellt einen Plan (`calendar_create_event`): Termin ohne Teilnehmer anlegen
    Add {
        #[arg(long)]
        title: String,
        /// Beginn, lokale Zeit `JJJJ-MM-TTTHH:MM` (mit `--all-day`: `JJJJ-MM-TT`)
        #[arg(long, visible_alias = "date")]
        start: String,
        /// Ende; mit `--all-day` der letzte Tag (Standard: ein Tag)
        #[arg(long, required_unless_present = "all_day")]
        end: Option<String>,
        #[arg(long)]
        all_day: bool,
        /// Name aus `calendar list`; ohne Angabe der erste beschreibbare Kalender
        #[arg(long)]
        calendar: Option<String>,
        #[arg(long)]
        location: Option<String>,
        #[arg(long)]
        notes: Option<String>,
        /// Hinweis vor Beginn (`2w`, `1d`, `3h`, `30m`) oder fester Zeitpunkt `JJJJ-MM-TTTHH:MM`; mehrfach möglich
        #[arg(long = "alert", value_parser = parse_alert)]
        alerts: Vec<EventAlert>,
        /// Wiederholung als iCalendar-RRULE, z. B. `FREQ=WEEKLY;COUNT=10`
        #[arg(long)]
        recurrence: Option<String>,
        #[arg(long)]
        url: Option<String>,
    },
    /// Kommende Termine der nächsten N Tage
    Events {
        #[arg(long, default_value_t = 7)]
        days: u32,
        #[arg(long)]
        calendar: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Exportiert kommende Termine als Markdown-Übersicht (inkl. YAML-Frontmatter)
    Export {
        #[arg(long)]
        output: PathBuf,
        #[arg(long, default_value_t = 14)]
        days: u32,
        #[arg(long)]
        calendar: Option<String>,
    },
}

/// `2w`, `1d`, `3h`, `30m` vor Beginn oder ein fester Zeitpunkt.
fn parse_alert(value: &str) -> Result<EventAlert, String> {
    if is_local_iso(value) {
        return Ok(EventAlert {
            at: Some(value.to_string()),
            ..Default::default()
        });
    }
    let unit = match value.chars().last() {
        Some('w') => 10_080,
        Some('d') => 1_440,
        Some('h') => 60,
        Some('m') => 1,
        _ => 0,
    };
    let minutes = value
        .get(..value.len().saturating_sub(1))
        .filter(|_| unit > 0)
        .and_then(|n| n.parse::<u32>().ok())
        .and_then(|n| n.checked_mul(unit))
        .ok_or("erwartet z. B. `2w`, `1d`, `3h`, `30m` oder `2027-02-15T09:00`")?;
    Ok(EventAlert {
        minutes_before: Some(minutes),
        ..Default::default()
    })
}

/// Hinweise zu Lücken einer Terminabfrage, für die Textausgabe.
fn print_calendar_gaps(unreadable: &[String], unexpanded: &[String]) {
    if !unreadable.is_empty() {
        println!("\nNicht lesbare Kalender: {}", unreadable.join(", "));
    }
    if !unexpanded.is_empty() {
        println!(
            "\nSerien ohne berechnete Vorkommen: {}",
            unexpanded.join(", ")
        );
    }
}

#[derive(Subcommand)]
enum RemindersAction {
    /// Altlasten sichtbar machen (nur lesend): überfällig, ohne Datum, doppelt, sehr alt, leere Listen
    Audit {
        /// Ab wie vielen Tagen eine offene Erinnerung als sehr alt gilt
        #[arg(long, default_value_t = 180)]
        older_than_days: u64,
    },
    /// Offene Erinnerungen auflisten
    List {
        #[arg(long)]
        list: Option<String>,
        #[arg(long)]
        overdue: bool,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Exportiert offene Erinnerungen als Markdown-Checkliste (`- [ ] ...`)
    Export {
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        list: Option<String>,
        #[arg(long)]
        overdue: bool,
    },
    /// Importiert Aufgaben (.md, .txt, .json, .jsonl, .csv) als geprüften Änderungsplan nach Apple Reminders
    Import {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        list: Option<String>,
    },
}

#[derive(Subcommand)]
enum BrokerAction {
    /// Broker starten (in einem Terminal mit Automation-Rechten); Profil und Config legt der Broker fest
    Serve {
        /// Socket-Pfad (Standard: im Datenordner, Rechte 0600)
        #[arg(long)]
        socket: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum HygieneAction {
    /// Alte und große Objekte sowie Build-Artefakte in den erlaubten Ordnern auflisten (nur lesend)
    Audit {
        /// Nur diese erlaubten Ordner prüfen (Standard: alle in `hygiene.allow_dirs`)
        #[arg(long = "dir")]
        dirs: Vec<String>,
        /// Ab wie vielen Tagen ohne Nutzung ein Objekt als alt gilt
        #[arg(long, default_value_t = 90)]
        older_than_days: u64,
        /// Ab welcher Größe (MB) ein Objekt als groß gilt
        #[arg(long, default_value_t = 100)]
        min_size_mb: u64,
    },
    /// Erstellt einen Plan (`files_trash`): Objekte in den Papierkorb legen, nichts wird gelöscht
    Trash {
        /// Pfade unterhalb der erlaubten Ordner
        #[arg(required = true)]
        paths: Vec<String>,
        /// Hinweis für die Vorschau
        #[arg(long)]
        label: Option<String>,
    },
}

#[derive(Subcommand)]
enum IndexAction {
    /// Index aktualisieren (geänderte Notizen und neue Mails; ohne Auswahl beides)
    Update {
        /// Nur Notizen
        #[arg(long)]
        notes: bool,
        /// Nur Mails
        #[arg(long)]
        mail: bool,
        #[arg(long)]
        account: Option<String>,
        #[arg(long, default_value = "INBOX")]
        mailbox: String,
        /// Wie viele der neuesten Mails des Postfachs berücksichtigt werden
        #[arg(long, default_value_t = 200)]
        limit: usize,
    },
    /// Im Index suchen (Wörter müssen alle vorkommen, Präfixe genügen)
    Search {
        query: String,
        /// `notes` oder `mail`
        #[arg(long)]
        source: Option<String>,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Größe und Inhalt des Index anzeigen
    Status,
    /// Index leeren
    Clear,
}

#[derive(Subcommand)]
enum MusicAction {
    /// Playlists der Mediathek auflisten
    Playlists,
    /// Titel der Mediathek oder einer Playlist auflisten (inkl. Track-ID)
    Tracks {
        #[arg(long)]
        playlist: Option<String>,
        #[arg(long, default_value_t = 100)]
        limit: usize,
    },
    /// Hörstatistik aus den Zählern der Mediathek (Top-Listen, Übersprungenes, lange nicht gehört, nie gespielt)
    Stats {
        /// Länge der Top-Listen
        #[arg(long, default_value_t = 20)]
        top: usize,
        /// Ab wie vielen Tagen ohne Wiedergabe ein Titel als „lange nicht gehört“ gilt
        #[arg(long, default_value_t = 365)]
        stale_days: u64,
        /// Alle Titel mit Zählern zusätzlich als CSV schreiben (z. B. für Numbers/Excel)
        #[arg(long)]
        csv: Option<PathBuf>,
    },
    /// Erstellt einen Plan (`music_playlist_add`): Playlist anlegen (falls nötig) und Titel per ID hinzufügen
    Add {
        #[arg(long)]
        playlist: String,
        /// Eine schon vorhandene Playlist erweitern (sonst Abbruch)
        #[arg(long)]
        allow_existing: bool,
        /// Track-IDs aus `macfly music tracks`
        #[arg(required = true)]
        track_ids: Vec<String>,
    },
}

#[derive(Subcommand)]
enum ShortcutsAction {
    /// Verfügbare macOS-Kurzbefehle inkl. Allowlist-Status anzeigen
    List,
}

#[derive(Subcommand)]
enum ContactsAction {
    /// Kontakte auflisten
    List {
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Kontakte nach Name, Firma, E-Mail oder Telefon suchen
    Search {
        query: String,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Aufräum-Audit: doppelte Namen, doppelte E-Mails, Kontakte ohne E-Mail/Telefon
    Audit {
        #[arg(long)]
        details: bool,
    },
    /// Exportiert Kontakte als Markdown-Steckbriefe (mit YAML-Frontmatter) in ein Verzeichnis
    Export {
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        query: Option<String>,
        #[arg(long, default_value_t = 0)]
        limit: usize,
    },
}

#[derive(Subcommand)]
enum SafariAction {
    /// Offene Safari-Tabs (Titel & URL) auflisten
    Tabs {
        #[arg(long)]
        query: Option<String>,
    },
    /// Offene Safari-Tabs als Markdown-Linkliste exportieren
    Export {
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        query: Option<String>,
    },
    /// Migriert offene Safari-Tabs über einen geprüften Änderungsplan als Sammelnotiz nach Apple Notes
    ToNote {
        #[arg(long, default_value = "00 · Eingang")]
        folder: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        query: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum SidecarArg {
    None,
    Xmp,
    Json,
    Both,
}

impl From<SidecarArg> for SidecarFormat {
    fn from(v: SidecarArg) -> Self {
        match v {
            SidecarArg::None => Self::None,
            SidecarArg::Xmp => Self::Xmp,
            SidecarArg::Json => Self::Json,
            SidecarArg::Both => Self::Both,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ConvertArg {
    Jpeg,
    Png,
    Tiff,
    Heic,
}

impl From<ConvertArg> for ImageFormat {
    fn from(v: ConvertArg) -> Self {
        match v {
            ConvertArg::Jpeg => Self::Jpeg,
            ConvertArg::Png => Self::Png,
            ConvertArg::Tiff => Self::Tiff,
            ConvertArg::Heic => Self::Heic,
        }
    }
}

#[derive(Subcommand)]
enum PhotosAction {
    /// Erstellt einen Plan (`photos_import`): Bilder eines Ordners in Fotos importieren (zeigt vorab einen Report)
    Import {
        /// Quellordner
        #[arg(long = "from")]
        from: String,
        /// Album, in das importiert wird (wird bei Bedarf angelegt)
        #[arg(long)]
        album: Option<String>,
        #[arg(long)]
        recursive: bool,
    },
    /// Alben mit Anzahl der Fotos auflisten
    Albums,
    /// Fotos und Videos mit Metadaten auflisten (neueste zuerst)
    List {
        #[arg(long)]
        album: Option<String>,
        /// Schlagwort (Teilwort, ohne Groß-/Kleinschreibung)
        #[arg(long)]
        keyword: Option<String>,
        /// Nur Aufnahmen ab diesem Datum (JJJJ-MM-TT)
        #[arg(long)]
        since: Option<String>,
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
    /// Exportplan erstellen: Originale oder gerenderte Fotos, optional mit XMP/JSON-Metadaten und Umwandlung
    Export {
        /// Zielordner (neue Dateien, nichts wird überschrieben)
        #[arg(long)]
        to: String,
        #[arg(long)]
        album: Option<String>,
        #[arg(long)]
        keyword: Option<String>,
        #[arg(long)]
        since: Option<String>,
        /// Einzelne Medien-IDs (aus `photos list`), mehrfach angebbar
        #[arg(long = "id")]
        ids: Vec<String>,
        /// Höchstens so viele Fotos exportieren (0 = alle Treffer)
        #[arg(long, default_value_t = 0)]
        limit: usize,
        /// Originaldateien statt gerenderter JPEGs mit Bearbeitungen
        #[arg(long)]
        originals: bool,
        /// Begleitdatei mit Titel, Beschreibung, Schlagwörtern, Datum und Ort
        #[arg(long, value_enum, default_value = "none")]
        sidecar: SidecarArg,
        /// Bilder mit dem macOS-Bordmittel `sips` umwandeln
        #[arg(long, value_enum)]
        convert: Option<ConvertArg>,
        /// Längste Kante in Pixeln (nur verkleinern, braucht --convert)
        #[arg(long)]
        max_size: Option<u32>,
        /// Qualität 1–100 für JPEG und HEIC (braucht --convert)
        #[arg(long)]
        quality: Option<u8>,
    },
}

#[derive(Subcommand)]
enum PlanAction {
    /// Erstellt einen geprüften Änderungsplan aus JSON-Datei oder stdin
    Create {
        #[arg(long)]
        input: Option<PathBuf>,
        #[arg(long)]
        stdin: bool,
        #[arg(long, default_value_t = 900)]
        ttl_secs: u64,
    },
    /// Beschreibt alle Plan-Operationen (Felder, Risiko, Beispiele) — Referenz zum Planbau, auch für Agenten
    Schema {
        /// Nur diese Aktion beschreiben, z. B. mail_move_batch
        action: Option<String>,
    },
    /// Listet gespeicherte Änderungspläne
    List,
    /// Zeigt Details, Diff-Vorschau und Freigabestatus eines Plans
    Inspect { plan_id: String },
    /// Gibt einen Plan nach Prüfung frei und führt ihn sofort aus (erfordert immer ein interaktives TTY)
    Approve {
        plan_id: String,
        /// Nur freigeben, nicht ausführen (Ausführung später mit `macfly plan apply`)
        #[arg(long)]
        no_apply: bool,
        /// Alle Einzelheiten und technischen Angaben anzeigen
        #[arg(long)]
        details: bool,
    },
    /// Führt einen zuvor freigegebenen Plan aus und protokolliert im Audit-Journal
    Apply {
        plan_id: String,
        /// Setzt einen teilweise ausgeführten Plan (partially_applied) ab der ersten offenen Operation fort
        #[arg(long)]
        resume: bool,
        /// Technische Angaben (Prüfsummen, Dateipfade) mit anzeigen
        #[arg(long)]
        details: bool,
    },
}

#[derive(Subcommand)]
enum ContextAction {
    /// Kompaktes Morgen-/Tages-Briefing (Termine 48h + Erinnerungen + ungelesene Mails + Notizen)
    DailyBrief {
        #[arg(long, default_value_t = 10)]
        mail_limit: usize,
        #[arg(long, default_value_t = 10)]
        notes_limit: usize,
    },
    /// 360°-Kunden-/Personen-Dossier über Contacts, Mail, Notes, Calendar und Reminders
    Person {
        query: String,
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    /// Bereitet den nächsten (oder gesuchten) Kalendertermin mit Mails, Kontakten & Notizen vor
    MeetingPrep {
        #[arg(long)]
        query: Option<String>,
        /// Erzeugt direkt einen Änderungsplan für eine vorbereitete Meeting-Notiz
        #[arg(long)]
        create_note: bool,
        #[arg(long, default_value = "00 · Eingang")]
        folder: String,
    },
    /// Wochenrückblick über geänderte Notizen, ungelesene Mails, überfällige Aufgaben & Safari-Tabs
    WeeklyReview,
}

#[derive(Subcommand)]
enum ReportAction {
    /// Erzeugt ein 360°-Dossier für eine Person/Firma als Typst (.typ), Markdown (.md) oder PDF (.pdf)
    Person {
        query: String,
        #[arg(long)]
        output: PathBuf,
    },
    /// Erzeugt das Daily Brief als Typst (.typ) oder PDF (.pdf)
    DailyBrief {
        #[arg(long)]
        output: PathBuf,
    },
    /// Erzeugt das Weekly Review als Typst (.typ) oder PDF (.pdf)
    WeeklyReview {
        #[arg(long)]
        output: PathBuf,
    },
}

#[derive(Subcommand)]
enum SkillAction {
    /// Gibt die fertige SKILL.md auf stdout aus
    Show,
    /// Speichert SKILL.md in ein Zielverzeichnis oder eine Datei (z. B. .claude/skills/macfly)
    Export {
        #[arg(long)]
        output: PathBuf,
    },
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ScheduleTask {
    DailyBrief,
    WeeklyReview,
    NotesAudit,
    /// Wendet `mail.rules` täglich an: vertrauter Regelsatz wird ausgeführt, sonst wartet der Plan auf dich
    MailTriage,
}

#[derive(Subcommand)]
enum ScheduleAction {
    /// Listet installierte MacFly LaunchAgents (~/Library/LaunchAgents/com.casoon.macfly.*.plist)
    List,
    /// Richtet eine tägliche lokale Routine über macOS launchd ein
    Install {
        #[arg(long)]
        name: String,
        #[arg(long, value_enum)]
        task: ScheduleTask,
        #[arg(long, default_value_t = 7)]
        hour: u8,
        #[arg(long, default_value_t = 30)]
        minute: u8,
        /// Nur die generierte .plist anzeigen, ohne sie zu installieren
        #[arg(long)]
        dry_run: bool,
    },
    /// Entfernt einen MacFly LaunchAgent
    Remove {
        #[arg(long)]
        name: String,
    },
}

#[derive(Serialize)]
struct DoctorReport {
    os: &'static str,
    osascript_available: bool,
    config_path: String,
    config_exists: bool,
    active_profile: String,
    preset: &'static str,
    notes_access: String,
    notes_accounts_count: Option<usize>,
    notes_total_count: Option<usize>,
    mail_access: String,
    mail_accounts_count: Option<usize>,
    mail_unread_count: Option<usize>,
    mail_signatures_count: Option<usize>,
    hints: Vec<String>,
}

/// Leitet den Aufruf an den Broker weiter, wenn `--broker` oder `MACFLY_BROKER` gesetzt ist.
fn forward_to_broker() -> Option<ExitCode> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // `broker` selbst und `mcp` (der MCP-Server leitet seine Werkzeug-Aufrufe selbst weiter) bleiben lokal.
    if matches!(args.first().map(String::as_str), Some("broker" | "mcp")) {
        return None;
    }
    let socket = broker::client_socket(&args)?;
    let args: Vec<String> = args.into_iter().filter(|a| a != "--broker").collect();
    let stdin = if !args.iter().any(|a| a == "--stdin") || io::stdin().is_terminal() {
        None
    } else {
        let mut buf = String::new();
        let _ = io::stdin().read_to_string(&mut buf);
        Some(buf)
    };
    Some(match broker::request(&socket, args, stdin) {
        Ok(resp) => {
            print!("{}", resp.stdout);
            eprint!("{}", resp.stderr);
            ExitCode::from(u8::try_from(resp.exit_code).unwrap_or(1))
        }
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    })
}

fn main() -> ExitCode {
    if let Some(code) = forward_to_broker() {
        return code;
    }
    let cli = Cli::parse();
    if let Ok((cfg, _, _)) = Config::load_or_default(cli.config.as_deref()) {
        Lang::set_configured(cfg.language);
    }
    match run(&cli) {
        Ok(()) => ExitCode::SUCCESS,
        // Mail zu beschäftigt: kein Fehlschlag, damit geplante Läufe nicht als fehlgeschlagen gelten.
        Err(err @ MacflyError::MailBusy(_)) => {
            match cli.format {
                OutputFormat::Pretty => eprintln!("{err}"),
                OutputFormat::Json | OutputFormat::Agent => {
                    let busy =
                        serde_json::json!({ "ok": true, "busy": true, "message": err.to_string() });
                    if let Ok(json) = serde_json::to_string_pretty(&busy) {
                        println!("{json}");
                    }
                }
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            match cli.format {
                OutputFormat::Pretty => ui::render_error(&err, cli.color.into()),
                OutputFormat::Json | OutputFormat::Agent => {
                    if let Ok(json) = serde_json::to_string_pretty(&err.to_envelope()) {
                        println!("{json}");
                    }
                }
            }
            ExitCode::FAILURE
        }
    }
}

fn run(cli: &Cli) -> Result<(), MacflyError> {
    match &cli.command {
        Commands::Config { action } => handle_config(cli, action),
        Commands::Doctor => handle_doctor(cli),
        Commands::Notes { action } => handle_notes(cli, action),
        Commands::Mail { action } => handle_mail(cli, action),
        Commands::Calendar { action } => handle_calendar(cli, action),
        Commands::Reminders { action } => handle_reminders(cli, action),
        Commands::Music { action } => handle_music(cli, action),
        Commands::Index { action } => handle_index(cli, action),
        Commands::Hygiene { action } => handle_hygiene(cli, action),
        Commands::Broker { action } => match action {
            BrokerAction::Serve { socket } => broker::serve(
                &socket.clone().unwrap_or_else(broker::default_socket),
                cli.profile.as_deref(),
                cli.config.as_deref(),
            ),
        },
        Commands::Shortcuts { action } => handle_shortcuts(cli, action),
        Commands::Contacts { action } => handle_contacts(cli, action),
        Commands::Safari { action } => handle_safari(cli, action),
        Commands::Photos { action } => handle_photos(cli, action),
        Commands::Plan { action } => handle_plan(cli, action),
        Commands::Context { action } => handle_context(cli, action),
        Commands::Report { action } => handle_report(cli, action),
        Commands::Skill { action } => handle_skill(cli, action),
        Commands::Schedule { action } => handle_schedule(cli, action),
        Commands::Policy => handle_policy(cli),
        Commands::History { limit } => handle_history(cli, *limit),
        Commands::Mcp => {
            let args: Vec<String> = std::env::args().skip(1).collect();
            if let Some(socket) = broker::client_socket(&args) {
                return mcp::run_mcp_server_via_broker(&socket);
            }
            let (cfg, _, _) = Config::load_or_default(cli.config.as_deref())?;
            let (profile_name, profile) = cfg.profile(cli.profile.as_deref())?;
            mcp::run_mcp_server(&cfg, profile_name, profile)
        }
    }
}

/// Gibt einen Plan aus — nie mit Prüfcode, damit ein Agent ihn nicht weiterreichen kann.
fn emit_plan(cli: &Cli, profile: &ProfileConfig, plan: &StoredPlan) -> Result<(), MacflyError> {
    let plan = plan.for_output(&profile.dlp);
    match cli.format {
        OutputFormat::Pretty => ui::render_plan(&plan, cli.color.into()),
        _ => emit_json(cli.format, &plan)?,
    }
    Ok(())
}

/// `--no-redact` und `--raw-html` nur, wenn ein Mensch am Terminal sitzt — nicht in Pipes, Skripten oder Agenten-Aufrufen.
fn ensure_redaction_bypass_allowed(bypass: bool) -> Result<(), MacflyError> {
    if bypass && !io::stdin().is_terminal() {
        return Err(MacflyError::ScopeDenied(
            "`--no-redact` und `--raw-html` sind nur in einem interaktiven Terminal erlaubt (Schutz vor ungefilterter Weitergabe an KI-Modelle)."
                .to_string(),
        ));
    }
    Ok(())
}

fn emit_json<T: Serialize>(format: OutputFormat, val: &T) -> Result<(), MacflyError> {
    match format {
        OutputFormat::Agent => println!("{}", serde_json::to_string(val)?),
        OutputFormat::Json | OutputFormat::Pretty => {
            println!("{}", serde_json::to_string_pretty(val)?)
        }
    }
    Ok(())
}

fn handle_config(cli: &Cli, action: &ConfigAction) -> Result<(), MacflyError> {
    match action {
        ConfigAction::Init {
            force,
            preset,
            language,
        } => {
            let interactive =
                matches!(cli.format, OutputFormat::Pretty) && io::stdin().is_terminal();
            let language = match language {
                Some(name) => Lang::parse(name).unwrap_or_default(),
                None if interactive => ask_language(cli.color.into())?,
                None => Lang::default(),
            };
            Lang::set_configured(language);
            let preset = match preset {
                Some(name) => Preset::parse(name).unwrap_or_default(),
                None if matches!(cli.format, OutputFormat::Pretty) && io::stdin().is_terminal() => {
                    ask_preset(language, cli.color.into())?
                }
                None => Preset::default(),
            };
            let path = Config::write_default(cli.config.as_deref(), *force, preset, language)?;
            match cli.format {
                OutputFormat::Pretty => println!(
                    "Config angelegt: {} (Sicherheitsstufe: {})\nDetails: macfly policy",
                    path.display(),
                    preset.name()
                ),
                _ => emit_json(
                    cli.format,
                    &serde_json::json!({
                        "ok": true,
                        "path": path.display().to_string(),
                        "preset": preset.name()
                    }),
                )?,
            }
            Ok(())
        }
        ConfigAction::Path => {
            let (_, path, exists) = Config::load_or_default(cli.config.as_deref())?;
            match cli.format {
                OutputFormat::Pretty => println!(
                    "{} ({})",
                    path.display(),
                    if exists {
                        "vorhanden"
                    } else {
                        "Default aktiv, noch nicht angelegt"
                    }
                ),
                _ => emit_json(
                    cli.format,
                    &serde_json::json!({ "path": path.display().to_string(), "exists": exists }),
                )?,
            }
            Ok(())
        }
        ConfigAction::Show => {
            let (cfg, _, _) = Config::load_or_default(cli.config.as_deref())?;
            emit_json(cli.format, &cfg)
        }
    }
}

fn cancelled_init() -> MacflyError {
    MacflyError::ConfigError {
        path: String::new(),
        detail: "Abgebrochen / cancelled".to_string(),
    }
}

fn ask_language(color: ColorMode) -> Result<Lang, MacflyError> {
    let picked = ui::choose(
        "MacFly · Language / Sprache",
        "config init",
        &[
            ("en", "English", "default"),
            ("de", "Deutsch", "Ausgaben von MacFly auf Deutsch"),
        ],
        color,
    )?;
    Ok(Lang::parse(&picked.ok_or_else(cancelled_init)?).unwrap_or_default())
}

fn ask_preset(lang: Lang, color: ColorMode) -> Result<Preset, MacflyError> {
    let desc = |p: Preset| match (p, lang) {
        (Preset::Strict, Lang::En) => {
            "Every change needs your approval in the terminal. For sensitive mailboxes and work machines."
        }
        (Preset::Balanced, Lang::En) => {
            "Creating notes, folders, mail drafts and reminders runs automatically (up to 5 operations). Moving, appending, deleting and shortcuts need your approval."
        }
        (Preset::Open, Lang::En) => {
            "Also moves, appends and deletes empty folders automatically. For clean-up and migration sessions. Shortcuts still need your approval."
        }
        (p, Lang::De) => p.description(),
    };
    let (heading, note) = match lang {
        Lang::En => (
            "Security level",
            "change later via \"preset\" in the config",
        ),
        Lang::De => (
            "Sicherheitsstufe",
            "später änderbar über \"preset\" in der Config",
        ),
    };
    let default = lang.t(" (Standard)", " (default)");
    let label = |p: Preset| {
        if p == Preset::default() {
            format!("{}{}", p.name(), default)
        } else {
            p.name().to_string()
        }
    };
    // Cursor starts on the first entry: the default goes first.
    let mut order = vec![Preset::default()];
    order.extend(Preset::ALL.into_iter().filter(|p| *p != Preset::default()));
    let labels: Vec<String> = order.iter().map(|p| label(*p)).collect();
    let descs: Vec<&str> = order.iter().map(|p| desc(*p)).collect();
    let choices: Vec<ui::Choice<'_>> = order
        .iter()
        .enumerate()
        .map(|(i, p)| (p.name(), labels[i].as_str(), descs[i]))
        .collect();
    let picked = ui::choose(heading, note, &choices, color)?;
    Ok(Preset::parse(&picked.ok_or_else(cancelled_init)?).unwrap_or_default())
}

#[derive(Serialize)]
struct PolicyReport {
    profile: String,
    preset: &'static str,
    preset_description: &'static str,
    auto_approved_actions: Vec<&'static str>,
    approval_required_actions: Vec<&'static str>,
    max_auto_operations: Option<usize>,
    notes_deny_folders: Vec<String>,
    notes_allow_folders: Vec<String>,
    mail_allow_accounts: Vec<String>,
    mail_deny_mailboxes: Vec<String>,
    shortcuts_allow: Vec<String>,
    dlp_enabled: bool,
    dlp_rules: Vec<String>,
    unredacted_reads: &'static str,
    never: Vec<&'static str>,
}

fn handle_policy(cli: &Cli) -> Result<(), MacflyError> {
    let (cfg, _, _) = Config::load_or_default(cli.config.as_deref())?;
    let (profile_name, profile) = cfg.profile(cli.profile.as_deref())?;
    let preset = profile.preset;
    let (auto, manual): (Vec<_>, Vec<_>) = ACTION_RISKS
        .iter()
        .partition(|(_, risk)| preset_allows(preset, *risk));
    let report = PolicyReport {
        profile: profile_name.to_string(),
        preset: preset.name(),
        preset_description: preset.description(),
        auto_approved_actions: auto.iter().map(|(a, _)| *a).collect(),
        approval_required_actions: manual.iter().map(|(a, _)| *a).collect(),
        max_auto_operations: (preset == Preset::Balanced).then_some(5),
        notes_deny_folders: profile.notes.deny_folders.clone(),
        notes_allow_folders: profile.notes.allow_folders.clone(),
        mail_allow_accounts: profile.mail.allow_accounts.clone(),
        mail_deny_mailboxes: profile.mail.deny_mailboxes.clone(),
        shortcuts_allow: profile.shortcuts.allow.clone(),
        dlp_enabled: profile.dlp.enabled,
        dlp_rules: profile.dlp.redact.clone(),
        unredacted_reads: "nur im interaktiven Terminal (--no-redact)",
        never: vec![
            "Mails senden (nur Entwürfe)",
            "Pläne über MCP freigeben",
            "gesperrte Ordner/Postfächer lesen oder ändern",
        ],
    };
    match cli.format {
        OutputFormat::Pretty => ui::render_policy(&report, cli.color.into()),
        _ => emit_json(cli.format, &report)?,
    }
    Ok(())
}

fn handle_doctor(cli: &Cli) -> Result<(), MacflyError> {
    let (cfg, cfg_path, cfg_exists) = Config::load_or_default(cli.config.as_deref())?;
    let (profile_name, profile) = cfg.profile(cli.profile.as_deref())?;

    let osascript_ok = Command::new("which")
        .arg("osascript")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);

    let mut hints = Vec::new();
    if profile.preset == Preset::Open {
        hints.push(
            "Sicherheitsstufe 'open': Verschieben, Anhängen und Löschen leerer Ordner laufen ohne Rückfrage. Für den Alltag 'balanced' empfohlen (macfly policy)."
                .to_string(),
        );
    }
    let notes_adapter = NotesAdapter::new(cfg.script_timeout_secs);
    let (notes_access, notes_acc, notes_total) = match notes_adapter.overview(profile_name, profile)
    {
        Ok(ov) => (
            "ok".to_string(),
            Some(ov.total_accounts),
            Some(ov.total_notes),
        ),
        Err(e) => {
            if let Some(h) = e.hint() {
                hints.push(h);
            }
            (e.code().to_string(), None, None)
        }
    };

    let mail_adapter = MailAdapter::new(cfg.script_timeout_secs);
    let (mail_access, mail_acc, mail_unread, mail_sigs) =
        match mail_adapter.overview(profile_name, profile) {
            Ok(ov) => (
                "ok".to_string(),
                Some(ov.total_accounts),
                Some(ov.total_unread),
                Some(ov.signatures.len()),
            ),
            Err(e) => {
                if let Some(h) = e.hint() {
                    hints.push(h);
                }
                (e.code().to_string(), None, None, None)
            }
        };

    let report = DoctorReport {
        os: std::env::consts::OS,
        osascript_available: osascript_ok,
        config_path: cfg_path.display().to_string(),
        config_exists: cfg_exists,
        active_profile: profile_name.to_string(),
        preset: profile.preset.name(),
        notes_access,
        notes_accounts_count: notes_acc,
        notes_total_count: notes_total,
        mail_access,
        mail_accounts_count: mail_acc,
        mail_unread_count: mail_unread,
        mail_signatures_count: mail_sigs,
        hints,
    };

    match cli.format {
        OutputFormat::Pretty => ui::render_doctor(
            report.os,
            report.osascript_available,
            &report.config_path,
            report.config_exists,
            &report.active_profile,
            report.preset,
            &report.notes_access,
            report.notes_accounts_count,
            report.notes_total_count,
            &report.mail_access,
            report.mail_accounts_count,
            report.mail_unread_count,
            report.mail_signatures_count,
            &report.hints,
            cli.color.into(),
        ),
        _ => emit_json(cli.format, &report)?,
    }
    Ok(())
}

fn handle_notes(cli: &Cli, action: &NotesAction) -> Result<(), MacflyError> {
    let (cfg, _, _) = Config::load_or_default(cli.config.as_deref())?;
    let (profile_name, profile) = cfg.profile(cli.profile.as_deref())?;
    let adapter = NotesAdapter::new(cfg.script_timeout_secs);

    match action {
        NotesAction::Overview => {
            let ov = adapter.overview(profile_name, profile)?;
            match cli.format {
                OutputFormat::Pretty => ui::render_notes_overview(&ov, cli.color.into()),
                _ => emit_json(cli.format, &ov)?,
            }
            Ok(())
        }
        NotesAction::Audit { details } => {
            let rep = adapter.audit(profile_name, profile)?;
            match cli.format {
                OutputFormat::Pretty => ui::render_notes_audit(&rep, *details, cli.color.into()),
                _ => emit_json(cli.format, &rep)?,
            }
            Ok(())
        }
        NotesAction::List {
            folder,
            account,
            limit,
        } => {
            let res = adapter.list(
                profile_name,
                profile,
                &ListNotesQuery {
                    account: account.clone(),
                    folder: folder.clone(),
                    query: None,
                    limit: *limit,
                },
            )?;
            print_notes_list(cli.format, &res)
        }
        NotesAction::Search {
            query,
            folder,
            account,
            limit,
        } => {
            let res = adapter.list(
                profile_name,
                profile,
                &ListNotesQuery {
                    account: account.clone(),
                    folder: folder.clone(),
                    query: Some(query.clone()),
                    limit: *limit,
                },
            )?;
            print_notes_list(cli.format, &res)
        }
        NotesAction::Read {
            id,
            raw_html,
            no_redact,
        } => {
            // HTML-Tags können Muster zerteilen, die Schwärzung greift dort nicht sicher.
            ensure_redaction_bypass_allowed(*no_redact || *raw_html)?;
            let note = adapter.read(profile_name, profile, id, *raw_html, *no_redact)?;
            match cli.format {
                OutputFormat::Pretty => {
                    println!("Titel:    {}", note.title);
                    println!("Ordner:   {} ({})", note.folder_path, note.account);
                    println!("ID:       {}", note.id);
                    println!("Revision: {}", note.revision);
                    if let Some(m) = &note.modified_at {
                        println!("Geändert: {m}");
                    }
                    if !note.fidelity.blocked_mutations.is_empty() {
                        println!(
                            "Fidelity: Rich-Content erkannt (blockiert: {})",
                            note.fidelity.blocked_mutations.join(", ")
                        );
                    }
                    if !note.redactions.is_empty() {
                        println!("DLP:      {:?}", note.redactions);
                    }
                    println!("------------------------------------------------------------");
                    println!("{}", note.body_text);
                }
                _ => emit_json(cli.format, &note)?,
            }
            Ok(())
        }
        NotesAction::Export {
            output,
            folder,
            account,
            limit,
            no_redact,
        } => {
            ensure_redaction_bypass_allowed(*no_redact)?;
            let list = adapter.list(
                profile_name,
                profile,
                &ListNotesQuery {
                    account: account.clone(),
                    folder: folder.clone(),
                    query: None,
                    limit: *limit,
                },
            )?;
            fs::create_dir_all(output)?;
            let mut exported_files = Vec::new();
            let mut used_paths = std::collections::HashSet::new();
            for summary in &list.notes {
                let detail = adapter.read(profile_name, profile, &summary.id, false, *no_redact)?;
                let rel_folder = if detail.folder_path.is_empty() {
                    sanitize_filename(&detail.folder)
                } else {
                    detail
                        .folder_path
                        .split('/')
                        .map(sanitize_filename)
                        .collect::<Vec<_>>()
                        .join("/")
                };
                let target_dir = output.join(&rel_folder);
                fs::create_dir_all(&target_dir)?;
                let fname = format!("{}.md", sanitize_filename(&detail.title));
                let file_path = target_dir.join(fname);
                let file_path = unique_export_path(file_path, &mut used_paths);
                let md = format!(
                    "---\ntitle: {:?}\nid: {:?}\naccount: {:?}\nfolder: {:?}\nmodified_at: {:?}\nrevision: {:?}\n---\n\n{}\n",
                    detail.title,
                    detail.id,
                    detail.account,
                    detail.folder_path,
                    detail.modified_at.clone().unwrap_or_default(),
                    detail.revision,
                    detail.body_text
                );
                fs::write(&file_path, md)?;
                exported_files.push(file_path.display().to_string());
            }
            match cli.format {
                OutputFormat::Pretty => {
                    println!(
                        "{} Notiz(en) als Markdown exportiert nach: {}",
                        exported_files.len(),
                        output.display()
                    );
                }
                _ => emit_json(
                    cli.format,
                    &serde_json::json!({
                        "ok": true,
                        "output_dir": output.display().to_string(),
                        "exported_count": exported_files.len(),
                        "files": exported_files,
                    }),
                )?,
            }
            Ok(())
        }
        NotesAction::Import {
            input,
            folder,
            account,
            recursive,
        } => {
            let files = collect_import_files(input, *recursive, is_supported_note_file)?;
            if files.is_empty() {
                return Err(MacflyError::PlanError(format!(
                    "Keine unterstützten Dateien (.md, .txt, .html, .json, .jsonl, .csv) gefunden unter {}",
                    input.display()
                )));
            }
            let mut operations = Vec::new();
            for path in &files {
                let raw = fs::read_to_string(path)?;
                let notes = parse_notes_from_str(path, &raw)?;
                for note in notes {
                    operations.push(PlanOperation::NotesCreate {
                        account: account.clone(),
                        folder: note.folder_override.unwrap_or_else(|| folder.clone()),
                        title: note.title,
                        body: note.body,
                    });
                }
            }
            let store = PlanStore::default_store();
            let proposal = PlanProposal {
                schema_version: "1.0".to_string(),
                summary: Some(format!(
                    "Notes-Import: {} Notiz(en) aus {} Datei(en) nach '{}'",
                    operations.len(),
                    files.len(),
                    folder
                )),
                operations,
            };
            let plan = store.create(profile_name, profile, proposal, 900)?;
            emit_plan(cli, profile, &plan)?;
            Ok(())
        }
    }
}

fn handle_mail(cli: &Cli, action: &MailAction) -> Result<(), MacflyError> {
    let (cfg, _, _) = Config::load_or_default(cli.config.as_deref())?;
    let (profile_name, profile) = cfg.profile(cli.profile.as_deref())?;
    let adapter = MailAdapter::new(cfg.script_timeout_secs);

    match action {
        MailAction::Audit {
            account,
            mailbox,
            days,
            scan,
        } => {
            let rep = adapter.audit(
                profile_name,
                profile,
                account.as_deref(),
                mailbox,
                *days,
                *scan,
            )?;
            if !matches!(cli.format, OutputFormat::Pretty) {
                return emit_json(cli.format, &rep);
            }
            println!(
                "{}: {} geprüft, {} ungelesen, {} markiert",
                rep.mailbox, rep.scanned, rep.unread, rep.flagged
            );
            println!("\nAbsender mit den meisten Mails");
            for s in &rep.top_senders {
                println!("  {:>4}  ({} ungelesen)  {}", s.count, s.unread, s.sender);
            }
            println!("\nNewsletter-Kandidaten (viele Mails, überwiegend ungelesen)");
            for s in &rep.newsletter_candidates {
                println!("  {:>4}  ({} ungelesen)  {}", s.count, s.unread, s.sender);
            }
            println!(
                "\nUngelesen seit mindestens {} Tagen ({})",
                rep.older_than_days,
                rep.old_unread.len()
            );
            for m in rep.old_unread.iter().take(15) {
                println!(
                    "  {}  {}  {}",
                    m.date_received
                        .as_deref()
                        .unwrap_or("?")
                        .get(..10)
                        .unwrap_or("?"),
                    m.local_id,
                    m.subject
                );
            }
            println!("\nAufräumen: Plan mit `mail_move_batch` oder `mail_flag` (siehe Doku).");
            Ok(())
        }
        MailAction::Attachments {
            account,
            mailbox,
            from,
            since,
            ext,
            limit,
            scan,
        } => {
            validate_since(since.as_deref())?;
            let res = adapter.attachments(
                profile_name,
                profile,
                &AttachmentQuery {
                    account: account.clone(),
                    mailbox: Some(mailbox.clone()),
                    from: from.clone(),
                    since: since.clone(),
                    ext: ext.clone(),
                    limit: *limit,
                    scan_limit: *scan,
                },
            )?;
            if !matches!(cli.format, OutputFormat::Pretty) {
                return emit_json(cli.format, &res);
            }
            if res.is_empty() {
                println!("Keine Mails mit passenden Anhängen gefunden.");
            }
            for m in &res {
                println!(
                    "{}  {}  {} — {}",
                    m.date_received
                        .as_deref()
                        .unwrap_or("?")
                        .get(..10)
                        .unwrap_or("?"),
                    m.local_id,
                    m.sender,
                    m.subject
                );
                for a in &m.attachments {
                    println!("      {} ({})", a.name, human_size(a.size_bytes));
                }
            }
            Ok(())
        }
        MailAction::SaveAttachments {
            account,
            mailbox,
            to,
            ext,
            local_ids,
        } => {
            // Der Betreff jeder Mail kommt als Gegenprobe in den Plan (eine ID allein kann falsch sein).
            let mut messages = Vec::new();
            for id in local_ids {
                let msg = adapter.read(
                    profile_name,
                    profile,
                    id,
                    Some(account.as_str()),
                    Some(mailbox.as_str()),
                    false,
                )?;
                messages.push(MailRef {
                    local_id: id.clone(),
                    subject: msg.subject,
                });
            }
            let store = PlanStore::default_store();
            let proposal = PlanProposal {
                schema_version: "1.0".to_string(),
                summary: Some(format!(
                    "Anhänge von {} Mail(s) nach '{to}' speichern",
                    local_ids.len()
                )),
                operations: vec![PlanOperation::MailSaveAttachments {
                    account: account.clone(),
                    mailbox: mailbox.clone(),
                    messages,
                    destination: to.clone(),
                    ext: ext.clone(),
                }],
            };
            let plan = store.create(profile_name, profile, proposal, 900)?;
            emit_plan(cli, profile, &plan)?;
            Ok(())
        }
        MailAction::Rules { action } => handle_mail_rules(
            cli,
            &adapter,
            cfg.script_timeout_secs,
            profile_name,
            profile,
            action,
        ),
        MailAction::Overview => {
            let ov = adapter.overview(profile_name, profile)?;
            match cli.format {
                OutputFormat::Pretty => ui::render_mail_overview(&ov, cli.color.into()),
                _ => emit_json(cli.format, &ov)?,
            }
            Ok(())
        }
        MailAction::Signatures => {
            let ov = adapter.overview(profile_name, profile)?;
            match cli.format {
                OutputFormat::Pretty => {
                    println!("Signaturen aus Apple Mail (Single Point of Truth):");
                    for s in &ov.signatures {
                        println!("\n  [{}] ({} Zeichen)", s.name, s.char_count);
                        println!("  {}", s.content_preview.replace('\n', "\n  "));
                    }
                }
                _ => emit_json(cli.format, &ov.signatures)?,
            }
            Ok(())
        }
        MailAction::List {
            account,
            mailbox,
            unread,
            limit,
            scan_limit,
        } => {
            let res = adapter.list(
                profile_name,
                profile,
                &ListMailQuery {
                    account: account.clone(),
                    mailbox: Some(mailbox.clone()),
                    unread_only: *unread,
                    query: None,
                    limit: *limit,
                    scan_limit: *scan_limit,
                    with_unsubscribe: false,
                },
            )?;
            print_mail_list(cli.format, &res)
        }
        MailAction::Search {
            query,
            account,
            mailbox,
            limit,
            scan_limit,
        } => {
            let res = adapter.list(
                profile_name,
                profile,
                &ListMailQuery {
                    account: account.clone(),
                    mailbox: Some(mailbox.clone()),
                    unread_only: false,
                    query: Some(query.clone()),
                    limit: *limit,
                    scan_limit: *scan_limit,
                    with_unsubscribe: false,
                },
            )?;
            print_mail_list(cli.format, &res)
        }
        MailAction::Read {
            local_id,
            account,
            mailbox,
            no_redact,
        } => {
            ensure_redaction_bypass_allowed(*no_redact)?;
            let msg = adapter.read(
                profile_name,
                profile,
                local_id,
                account.as_deref(),
                mailbox.as_deref(),
                *no_redact,
            )?;
            match cli.format {
                OutputFormat::Pretty => {
                    println!("Betreff:  {}", msg.subject);
                    println!("Von:      {}", msg.sender);
                    if !msg.to.is_empty() {
                        println!("An:       {}", msg.to.join(", "));
                    }
                    println!("Postfach: {}/{}", msg.account, msg.mailbox);
                    println!("Local-ID: {}  |  Stabile ID: {}", msg.local_id, msg.id);
                    if !msg.redactions.is_empty() {
                        println!("DLP:      {:?}", msg.redactions);
                    }
                    println!("Hinweis:  {}", msg.content_warning);
                    println!("------------------------------------------------------------");
                    println!("{}", msg.body_text);
                }
                _ => emit_json(cli.format, &msg)?,
            }
            Ok(())
        }
        MailAction::Export {
            output,
            account,
            mailbox,
            query,
            unread,
            limit,
            no_redact,
        } => {
            ensure_redaction_bypass_allowed(*no_redact)?;
            let mut list = adapter.list(
                profile_name,
                profile,
                &ListMailQuery {
                    account: account.clone(),
                    mailbox: Some(mailbox.clone()),
                    unread_only: *unread,
                    query: query.clone(),
                    limit: usize::MAX,
                    scan_limit: usize::MAX,
                    with_unsubscribe: false,
                },
            )?;
            if *limit > 0 {
                list.messages.truncate(*limit);
            }
            fs::create_dir_all(output)?;
            let mut exported_files = Vec::new();
            for summary in &list.messages {
                let detail = adapter.read(
                    profile_name,
                    profile,
                    &summary.local_id,
                    Some(&summary.account),
                    Some(&summary.mailbox),
                    *no_redact,
                )?;
                let date_prefix = detail
                    .date_received
                    .as_deref()
                    .and_then(|s| s.get(..10))
                    .unwrap_or("undated");
                let fname = format!(
                    "{}-{}-{}.md",
                    date_prefix,
                    detail.local_id,
                    sanitize_filename(&detail.subject)
                );
                let file_path = output.join(fname);
                let md = format!(
                    "---\nsubject: {:?}\nfrom: {:?}\nto: {:?}\ncc: {:?}\ndate_received: {:?}\naccount: {:?}\nmailbox: {:?}\nlocal_id: {:?}\ntrust_level: \"untrusted_external\"\n---\n\n{}\n",
                    detail.subject,
                    detail.sender,
                    detail.to,
                    detail.cc,
                    detail.date_received.clone().unwrap_or_default(),
                    detail.account,
                    detail.mailbox,
                    detail.local_id,
                    detail.body_text
                );
                fs::write(&file_path, md)?;
                exported_files.push(file_path.display().to_string());
            }
            match cli.format {
                OutputFormat::Pretty => {
                    println!(
                        "{} E-Mail(s) als Markdown exportiert nach: {}",
                        exported_files.len(),
                        output.display()
                    );
                }
                _ => emit_json(
                    cli.format,
                    &serde_json::json!({
                        "ok": true,
                        "output_dir": output.display().to_string(),
                        "exported_count": exported_files.len(),
                        "files": exported_files,
                    }),
                )?,
            }
            Ok(())
        }
    }
}

fn handle_plan(cli: &Cli, action: &PlanAction) -> Result<(), MacflyError> {
    let (cfg, _, _) = Config::load_or_default(cli.config.as_deref())?;
    let (profile_name, profile) = cfg.profile(cli.profile.as_deref())?;
    let store = PlanStore::default_store();

    match action {
        PlanAction::Create {
            input,
            stdin,
            ttl_secs,
        } => {
            let raw = if *stdin {
                let mut buf = String::new();
                io::stdin().read_to_string(&mut buf)?;
                buf
            } else if let Some(path) = input {
                fs::read_to_string(path)?
            } else {
                return Err(MacflyError::PlanError(
                    "Bitte --input <datei.json> oder --stdin angeben".to_string(),
                ));
            };
            let proposal: PlanProposal = serde_json::from_str(&raw)?;
            let plan = store.create(profile_name, profile, proposal, *ttl_secs)?;
            let plan = CalendarAdapter::new(cfg.script_timeout_secs)
                .warn_about_duplicates(&store, plan)?;
            emit_plan(cli, profile, &plan)?;
            Ok(())
        }
        PlanAction::Schema { action } => {
            let schema =
                macfly_core::plan_schema::schema_json(action.as_deref()).ok_or_else(|| {
                    MacflyError::PlanError(format!(
                        "Unbekannte Aktion `{}`. Bekannt: {}",
                        action.as_deref().unwrap_or(""),
                        macfly_core::plan_schema::action_names().join(", ")
                    ))
                })?;
            match cli.format {
                OutputFormat::Pretty => {
                    let md = macfly_core::plan_schema::render_operations_markdown();
                    match action {
                        None => print!("{md}"),
                        Some(a) => {
                            let marker = format!("### `{a}`");
                            let start = md.find(&marker).unwrap_or(0);
                            let rest = &md[start..];
                            let end = rest[marker.len()..]
                                .find("\n### ")
                                .map(|i| i + marker.len() + 1)
                                .unwrap_or(rest.len());
                            print!("{}", &rest[..end]);
                        }
                    }
                    Ok(())
                }
                _ => emit_json(cli.format, &schema),
            }
        }
        PlanAction::List => {
            let plans = store.list()?;
            match cli.format {
                OutputFormat::Pretty => {
                    if plans.is_empty() {
                        println!("Keine Änderungspläne vorhanden.");
                    } else {
                        for p in &plans {
                            println!(
                                "  {}  [{:?}]  {:?}  ({} Ops)  {}",
                                p.plan_id,
                                p.status,
                                p.risk_level,
                                p.operations.len(),
                                p.summary
                            );
                        }
                    }
                }
                _ => {
                    let plans: Vec<_> = plans.iter().map(|p| p.for_output(&profile.dlp)).collect();
                    emit_json(cli.format, &plans)?
                }
            }
            Ok(())
        }
        PlanAction::Inspect { plan_id } => {
            let plan = store.load(plan_id)?;
            emit_plan(cli, profile, &plan)?;
            Ok(())
        }
        PlanAction::Approve {
            plan_id,
            no_apply,
            details,
        } => {
            if !io::stdin().is_terminal() {
                return Err(MacflyError::ApprovalError(
                    "Plan-Freigabe erfordert immer ein interaktives Terminal (Schutz gegen Self-Approval durch Agenten oder Skripte)."
                        .to_string(),
                ));
            }
            let plan = store.load(plan_id)?;
            let lang = Lang::detect();
            ui::render_plan_for_approval(&plan, cli.color.into(), lang, *details);
            let system = profile.approval == ApprovalMethod::System;
            let mut touch_id_ok = false;
            if profile.approval != ApprovalMethod::Code {
                let short = plan.plan_hash.chars().take(12).collect::<String>();
                let reason = format!(
                    "{} {} ({short})",
                    lang.t("macfly: Plan freigeben", "macfly: approve plan"),
                    plan.plan_id
                );
                println!(
                    "\n{}",
                    if system {
                        lang.t("Bitte am Mac bestätigen …", "Confirm on your Mac …")
                    } else {
                        lang.t("Bitte Touch ID bestätigen …", "Confirm with Touch ID …")
                    }
                );
                match touch_id::authenticate(&reason, system, 120)? {
                    TouchIdResult::Approved => touch_id_ok = true,
                    TouchIdResult::Denied => {
                        return Err(MacflyError::ApprovalError(
                            lang.t("Touch ID abgelehnt.", "Touch ID was declined.")
                                .to_string(),
                        ));
                    }
                    TouchIdResult::Unavailable => eprintln!(
                        "{}",
                        lang.t(
                            "Touch ID nicht verfügbar, Prüfcode wird verwendet.",
                            "Touch ID unavailable, using the confirmation code."
                        )
                    ),
                }
            }
            let approved = if touch_id_ok {
                if system {
                    store.approve_system_auth(plan_id)?
                } else {
                    store.approve_touch_id(plan_id)?
                }
            } else {
                print!(
                    "\n{}",
                    match lang {
                        Lang::De =>
                            format!("Zur Freigabe Prüfcode '{}' eingeben: ", plan.approval_code),
                        Lang::En => format!(
                            "Type the confirmation code '{}' to approve: ",
                            plan.approval_code
                        ),
                    }
                );
                io::stdout().flush()?;
                let mut answer = String::new();
                io::stdin().read_line(&mut answer)?;
                store.approve(plan_id, answer.trim())?
            };
            if *no_apply {
                match cli.format {
                    OutputFormat::Pretty => {
                        println!(
                            "{}\n  macfly plan apply {}",
                            lang.t("Freigegeben. Ausführen mit:", "Approved. Run it with:"),
                            approved.plan_id
                        );
                    }
                    _ => emit_json(cli.format, &approved.for_output(&profile.dlp))?,
                }
                return Ok(());
            }
            if matches!(cli.format, OutputFormat::Pretty) {
                println!(
                    "\n{}\n",
                    lang.t("Freigegeben, wird ausgeführt …", "Approved, running …")
                );
            }
            run_apply(
                cli,
                &store,
                cfg.script_timeout_secs,
                profile_name,
                profile,
                plan_id,
                false,
                *details,
            )
        }
        PlanAction::Apply {
            plan_id,
            resume,
            details,
        } => run_apply(
            cli,
            &store,
            cfg.script_timeout_secs,
            profile_name,
            profile,
            plan_id,
            *resume,
            *details,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_apply(
    cli: &Cli,
    store: &PlanStore,
    timeout_secs: u64,
    profile_name: &str,
    profile: &macfly_core::config::ProfileConfig,
    plan_id: &str,
    resume: bool,
    details: bool,
) -> Result<(), MacflyError> {
    let journal = AuditJournal::default_journal();
    let (mails, _) = move_totals(&store.load(plan_id)?.operations);
    let lang = Lang::detect();
    let progress = (mails > 0).then(|| {
        CliProgress::start(
            cli.color.into(),
            matches!(cli.format, OutputFormat::Pretty),
            &lang.t("Mails verschieben", "Move mails"),
        )
    });
    let report = match apply_approved_plan_with_progress(
        store,
        &journal,
        plan_id,
        profile_name,
        profile,
        timeout_secs,
        resume,
        &|e| {
            if let Some(p) = &progress {
                p.event(&e);
            }
        },
    ) {
        Ok(report) => {
            if let Some(p) = &progress {
                p.finish(
                    Verdict::Passed,
                    &lang.t(&format!("{mails} Mails"), &format!("{mails} mails")),
                );
            }
            report
        }
        Err(e) => {
            if let Some(p) = &progress {
                p.finish(Verdict::Failed, &lang.t("abgebrochen", "stopped"));
            }
            return Err(e);
        }
    };
    match cli.format {
        OutputFormat::Pretty => {
            let plan = store.load(plan_id)?;
            ui::render_apply_report(&report, &plan, cli.color.into(), Lang::detect(), details);
        }
        _ => emit_json(cli.format, &report)?,
    }
    Ok(())
}

/// `macfly mail rules …`: prüfen, Plan anlegen, Regelsatz vertrauen, vertraut ausführen.
fn handle_mail_rules(
    cli: &Cli,
    adapter: &MailAdapter,
    timeout_secs: u64,
    profile_name: &str,
    profile: &macfly_core::config::ProfileConfig,
    action: &MailRulesAction,
) -> Result<(), MacflyError> {
    let notify = matches!(action, MailRulesAction::Run { notify: true, .. });
    let (scan_limit, ttl_days, create_plan, run) = match action {
        MailRulesAction::Init {
            template,
            account,
            target,
        } => {
            let rules = mail_rules::template_rules(template, account, target.as_deref())?;
            println!("{}", serde_json::to_string_pretty(&rules)?);
            return Ok(());
        }
        MailRulesAction::Add { file, stdin } => {
            return handle_mail_rules_add(cli, profile_name, file.as_deref(), *stdin);
        }
        MailRulesAction::Check { scan_limit } => (*scan_limit, 0, false, false),
        MailRulesAction::Plan {
            scan_limit,
            ttl_days,
        } => (*scan_limit, *ttl_days, true, false),
        MailRulesAction::Run {
            scan_limit,
            ttl_days,
            ..
        } => (*scan_limit, *ttl_days, true, true),
        MailRulesAction::Undo {
            plan,
            scan_limit,
            ttl_days,
        } => {
            return handle_mail_rules_undo(
                cli,
                adapter,
                profile_name,
                profile,
                plan.as_deref(),
                *scan_limit,
                *ttl_days,
            );
        }
        MailRulesAction::Trust { max_mails, revoke } => {
            return handle_mail_rules_trust(
                cli,
                adapter,
                profile_name,
                profile,
                *max_mails,
                *revoke,
            );
        }
    };
    let pretty = matches!(cli.format, OutputFormat::Pretty);
    let lang = Lang::detect();
    let scan_progress = CliProgress::start(
        cli.color.into(),
        pretty,
        &lang.t(
            "Postfächer lesen und Regeln prüfen",
            "Read mailboxes and check rules",
        ),
    );
    let out = match mail_rules::evaluate(
        adapter,
        profile_name,
        profile,
        scan_limit,
        create_plan,
        &|e| scan_progress.event(&e),
    ) {
        Ok(out) => out,
        Err(e) => {
            scan_progress.finish(Verdict::Failed, &lang.t("abgebrochen", "stopped"));
            return Err(e);
        }
    };
    let scanned: usize = out.scanned.iter().map(|(_, _, n)| n).sum();
    scan_progress.finish(
        Verdict::Passed,
        &lang.t(&format!("{scanned} Mails"), &format!("{scanned} mails")),
    );
    if !out.unreadable.is_empty() {
        eprintln!(
            "Nicht lesbar, Regeln dort übersprungen: {}",
            out.unreadable.join(", ")
        );
    }
    let total: usize = out.hits.iter().map(|h| h.messages.len()).sum();
    let trust = mail_trust::load(profile_name)?;
    let trusted = trust
        .as_ref()
        .filter(|t| t.matches(profile_name, &profile.mail));
    if !create_plan {
        if !matches!(cli.format, OutputFormat::Pretty) {
            return emit_json(cli.format, &out);
        }
        for (acc, mb, n) in &out.scanned {
            println!("{acc} / {mb}: {n} Mails geprüft");
        }
        for r in &out.rules {
            let note = if r.target_missing {
                "  (Zielpostfach fehlt, übersprungen)"
            } else {
                ""
            };
            let protected = if r.protected > 0 {
                format!("  ({} geschützt, bleiben liegen)", r.protected)
            } else {
                String::new()
            };
            println!(
                "  {:>4}  {}  {} → {}{}{}",
                r.matched, r.rule, r.from_mailbox, r.to_mailbox, note, protected
            );
        }
        println!("Gesamt: {total} Mails würden verschoben (nichts geändert).");
        match (&trust, trusted) {
            (_, Some(t)) => println!(
                "Vertrauen: aktiv (bis {} Mails je Lauf automatisch freigegeben).",
                t.max_mails
            ),
            (Some(_), None) => {
                println!("Vertrauen: ungültig, die Regeln wurden seit der Bestätigung geändert.")
            }
            (None, None) => println!("Vertrauen: keines, jeder Plan braucht deine Freigabe."),
        }
        return Ok(());
    }
    if total == 0 {
        match cli.format {
            OutputFormat::Pretty => println!("Keine Mails treffen eine Regel, kein Plan nötig."),
            _ => emit_json(
                cli.format,
                &serde_json::json!({ "ok": true, "matched": 0, "plan": null }),
            )?,
        }
        return Ok(());
    }
    let store = PlanStore::default_store();
    let proposal = PlanProposal {
        schema_version: "1.0".to_string(),
        summary: Some(format!(
            "Mail-Regeln: {total} Mail(s) in {} Ordner verschieben",
            out.hits.len()
        )),
        operations: mail_rules::to_operations(&out.hits),
    };
    let plan = store.create(profile_name, profile, proposal, ttl_days * 86_400)?;
    let record = mail_undo::MailRunRecord::from_operations(
        &plan.plan_id,
        profile_name,
        plan.created_at_unix,
        &plan.operations,
        |account, mailbox, local_id| {
            out.hits
                .iter()
                .filter(|h| h.account == account && h.from_mailbox == mailbox)
                .flat_map(|h| &h.messages)
                .find(|m| m.local_id == local_id)
                .and_then(|m| m.rfc_message_id.clone())
        },
    );
    mail_undo::save(&record)?;
    let protected: usize = out.hits.iter().map(|h| h.protected).sum();
    let skipped: usize = out
        .rules
        .iter()
        .filter(|r| r.target_missing)
        .map(|r| r.matched)
        .sum();
    if run {
        let approved = match trusted {
            Some(t) => {
                match store.approve_trusted_mail_rules(&plan.plan_id, &t.rules_hash, t.max_mails) {
                    Ok(_) => true,
                    Err(e) => {
                        eprintln!("Plan bleibt zur Freigabe liegen: {e}");
                        false
                    }
                }
            }
            None => {
                eprintln!(
                    "Plan bleibt zur Freigabe liegen: dem Regelsatz ist nicht (mehr) vertraut (`macfly mail rules trust`)."
                );
                false
            }
        };
        let journal = AuditJournal::default_journal();
        let mut summary = RunSummary {
            plan_id: plan.plan_id.clone(),
            applied: false,
            moved: Vec::new(),
            waiting: total,
            protected,
            skipped,
        };
        if approved {
            let move_progress = CliProgress::start(
                cli.color.into(),
                pretty,
                &lang.t("Mails verschieben", "Move mails"),
            );
            let report = match apply_approved_plan_with_progress(
                &store,
                &journal,
                &plan.plan_id,
                profile_name,
                profile,
                timeout_secs,
                false,
                &|e| move_progress.event(&e),
            ) {
                Ok(report) => report,
                Err(e) => {
                    move_progress.finish(Verdict::Failed, &lang.t("abgebrochen", "stopped"));
                    return Err(e);
                }
            };
            move_progress.finish(
                Verdict::Passed,
                &lang.t(&format!("{total} Mails"), &format!("{total} mails")),
            );
            let done = store.load(&plan.plan_id)?;
            summary.applied = true;
            summary.moved = moved_per_mailbox(&done);
            summary.waiting = total - summary.moved.iter().map(|(_, n)| n).sum::<usize>();
            match cli.format {
                OutputFormat::Pretty => {
                    ui::render_apply_report(
                        &report,
                        &done,
                        cli.color.into(),
                        Lang::detect(),
                        false,
                    );
                }
                _ => emit_json(cli.format, &with_summary(&report, &summary)?)?,
            }
        } else {
            match cli.format {
                OutputFormat::Pretty => emit_plan(cli, profile, &plan)?,
                _ => emit_json(
                    cli.format,
                    &with_summary(&plan.for_output(&profile.dlp), &summary)?,
                )?,
            }
        }
        if matches!(cli.format, OutputFormat::Pretty) {
            println!("\n{}", summary.text());
        }
        let _ = journal.append(&JournalEntry {
            timestamp_unix: macfly_core::plan::now_unix(),
            plan_id: plan.plan_id.clone(),
            profile: profile_name.to_string(),
            plan_hash: plan.plan_hash.clone(),
            status: "summary".to_string(),
            operations_count: 1,
            details: vec![summary.text()],
        });
        if notify {
            send_notification("macfly: Mail aufgeräumt", &summary.notification_body());
        }
        return Ok(());
    }
    emit_plan(cli, profile, &plan)?;
    Ok(())
}

/// Anzahl erfolgreich verschobener Mails je Zielpostfach (nach `Konto/Postfach`).
fn moved_per_mailbox(plan: &StoredPlan) -> Vec<(String, usize)> {
    let mut by_box: Vec<(String, usize)> = Vec::new();
    for rec in plan.completed_ops.iter().filter(|r| r.succeeded) {
        if let Some(PlanOperation::MailMoveBatch {
            to_mailbox,
            messages,
            ..
        }) = plan.operations.get(rec.index)
        {
            match by_box.iter_mut().find(|(n, _)| n == to_mailbox) {
                Some((_, n)) => *n += messages.len(),
                None => by_box.push((to_mailbox.clone(), messages.len())),
            }
        }
    }
    by_box
}

/// Kurze Rückmeldung nach `mail rules run`. Enthält nur Anzahlen und Ordnernamen, nie Betreffzeilen.
#[derive(Serialize)]
struct RunSummary {
    plan_id: String,
    applied: bool,
    /// Verschobene Mails je Zielpostfach.
    moved: Vec<(String, usize)>,
    /// Mails, die auf Freigabe warten (Plan nicht automatisch freigegeben oder fehlgeschlagen).
    waiting: usize,
    protected: usize,
    skipped: usize,
}

impl RunSummary {
    fn moved_total(&self) -> usize {
        self.moved.iter().map(|(_, n)| n).sum()
    }

    fn folders(&self) -> String {
        self.moved
            .iter()
            .map(|(b, n)| format!("{b} {n}"))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn extras(&self) -> String {
        let mut parts = Vec::new();
        if self.protected > 0 {
            parts.push(format!("{} geschützt", self.protected));
        }
        if self.skipped > 0 {
            parts.push(format!("{} übersprungen (Zielordner fehlt)", self.skipped));
        }
        parts.join(", ")
    }

    fn text(&self) -> String {
        let mut line = if self.applied {
            format!(
                "Zusammenfassung: {} Mail(s) verschoben ({})",
                self.moved_total(),
                self.folders()
            )
        } else {
            format!(
                "Zusammenfassung: {} Mail(s) warten auf Freigabe",
                self.waiting
            )
        };
        if self.applied && self.waiting > 0 {
            line.push_str(&format!(", {} nicht ausgeführt", self.waiting));
        }
        let extras = self.extras();
        if !extras.is_empty() {
            line.push_str(&format!("; {extras}"));
        }
        line.push_str(&format!(". Plan {}", self.plan_id));
        if self.applied && self.moved_total() > 0 {
            line.push_str(&format!(
                ". Zurück mit: macfly mail rules undo --plan {}",
                self.plan_id
            ));
        }
        line
    }

    fn notification_body(&self) -> String {
        let mut body = if self.applied {
            format!(
                "{} Mail(s) verschoben: {}",
                self.moved_total(),
                self.folders()
            )
        } else {
            format!("{} Mail(s) warten auf deine Freigabe", self.waiting)
        };
        let extras = self.extras();
        if !extras.is_empty() {
            body.push_str(&format!(". {extras}"));
        }
        body
    }
}

/// Hängt die Zusammenfassung als Feld `run_summary` an ein JSON-Objekt (`summary` ist der Text des Plans).
fn with_summary<T: Serialize>(
    value: &T,
    summary: &RunSummary,
) -> Result<serde_json::Value, MacflyError> {
    let mut v = serde_json::to_value(value)?;
    if let Some(o) = v.as_object_mut() {
        o.insert("run_summary".to_string(), serde_json::to_value(summary)?);
    }
    Ok(v)
}

/// macOS-Mitteilung per `osascript`; Text wird als Argument übergeben, nicht in das Skript eingebaut.
fn send_notification(title: &str, body: &str) {
    let status = Command::new("osascript")
        .args([
            "-e",
            "on run argv",
            "-e",
            "display notification (item 1 of argv) with title (item 2 of argv)",
            "-e",
            "end run",
            "--",
            body,
            title,
        ])
        .stdout(std::process::Stdio::null())
        .status();
    if !matches!(status, Ok(s) if s.success()) {
        eprintln!("Mitteilung konnte nicht gesendet werden.");
    }
}

/// `macfly mail rules undo`: Plan zum Zurückverschieben anlegen (Freigabe wie bei jedem Plan).
fn handle_mail_rules_undo(
    cli: &Cli,
    adapter: &MailAdapter,
    profile_name: &str,
    profile: &macfly_core::config::ProfileConfig,
    plan_id: Option<&str>,
    scan_limit: usize,
    ttl_days: u64,
) -> Result<(), MacflyError> {
    let store = PlanStore::default_store();
    let record = match plan_id {
        Some(id) => mail_undo::load(id)?.ok_or_else(|| {
            MacflyError::NotFound(format!(
                "Keine Aufzeichnung für Plan '{id}' (nur Läufe von `mail rules plan/run` lassen sich zurücknehmen)"
            ))
        })?,
        None => mail_undo::list(profile_name)?
            .into_iter()
            .find(|r| {
                r.undo_plan_id.is_none()
                    && store.load(&r.plan_id).is_ok_and(|p| p.has_started())
            })
            .ok_or_else(|| {
                MacflyError::NotFound("Kein ausgeführter Regel-Lauf zum Zurücknehmen".to_string())
            })?,
    };
    if record.profile != profile_name {
        return Err(MacflyError::PlanError(format!(
            "Der Lauf gehört zum Profil '{}', nicht zu '{profile_name}'",
            record.profile
        )));
    }
    let run_plan = store.load(&record.plan_id)?;
    if !run_plan.has_started() {
        return Err(MacflyError::PlanError(format!(
            "Plan '{}' wurde nicht ausgeführt (Status {:?}), es gibt nichts zurückzunehmen",
            record.plan_id, run_plan.status
        )));
    }
    if let Some(undo_id) = &record.undo_plan_id
        && store
            .load(undo_id)
            .is_ok_and(|p| p.status == PlanStatus::Applied)
    {
        return Err(MacflyError::PlanError(format!(
            "Der Lauf wurde bereits mit Plan '{undo_id}' zurückgenommen"
        )));
    }
    let listing_error = std::cell::RefCell::new(None);
    let built = mail_undo::build_undo(&record, |account, mailbox| {
        match adapter
            .list_with(
                profile_name,
                profile,
                &ListMailQuery {
                    account: Some(account.to_string()),
                    mailbox: Some(mailbox.to_string()),
                    unread_only: false,
                    query: None,
                    limit: scan_limit,
                    scan_limit,
                    with_unsubscribe: false,
                },
                &ScanOptions::default(),
            )
            .and_then(|res| {
                require_readable(res.returned, &res.unreadable_mailboxes)?;
                Ok(res)
            }) {
            Ok(res) => res.messages,
            Err(e) => {
                *listing_error.borrow_mut() = Some(e);
                Vec::new()
            }
        }
    });
    if let Some(e) = listing_error.into_inner() {
        return Err(e);
    }
    if built.operations.is_empty() {
        return Err(MacflyError::PlanError(format!(
            "Keine der {} verschobenen Mails im Zielpostfach gefunden (Suche: {scan_limit} neueste; mit --scan-limit erweitern)",
            built.missing
        )));
    }
    let proposal = PlanProposal {
        schema_version: "1.0".to_string(),
        summary: Some(format!(
            "{} {} Mail(s) aus Plan {} zurückverschieben",
            mail_undo::UNDO_SUMMARY_PREFIX,
            built.found,
            record.plan_id
        )),
        operations: built.operations,
    };
    let plan = store.create(profile_name, profile, proposal, ttl_days * 86_400)?;
    let mut updated = record;
    updated.undo_plan_id = Some(plan.plan_id.clone());
    mail_undo::save(&updated)?;
    if built.missing > 0 {
        eprintln!(
            "{} Mail(s) nicht mehr im Zielpostfach gefunden, sie bleiben, wo sie sind.",
            built.missing
        );
    }
    emit_plan(cli, profile, &plan)?;
    Ok(())
}

/// `macfly mail rules add`: Regeln nach Bestätigung im Terminal in die Config schreiben.
fn handle_mail_rules_add(
    cli: &Cli,
    profile_name: &str,
    file: Option<&std::path::Path>,
    from_stdin: bool,
) -> Result<(), MacflyError> {
    let denied = |why: &str| {
        MacflyError::ApprovalError(format!(
            "Regeln hinzufügen ändert deine Konfiguration dauerhaft und braucht immer ein interaktives Terminal ({why})."
        ))
    };
    if !io::stderr().is_terminal() || (!from_stdin && !io::stdin().is_terminal()) {
        return Err(denied("kein Terminal"));
    }
    let mut tty = fs::File::open("/dev/tty").map_err(|_| denied("kein /dev/tty"))?;
    let json = if from_stdin {
        let mut s = String::new();
        io::stdin().read_to_string(&mut s)?;
        s
    } else {
        fs::read_to_string(file.expect("clap: --file oder --stdin"))?
    };
    let (cfg, cfg_path, exists) = Config::load_or_default(cli.config.as_deref())?;
    if !exists {
        return Err(MacflyError::ConfigError {
            path: cfg_path.display().to_string(),
            detail: "Config existiert nicht (zuerst `macfly config init`)".to_string(),
        });
    }
    let (_, profile) = cfg.profile(Some(profile_name))?;
    let new = mail_rules::parse_new_rules(&json, &profile.mail.rules)?;
    eprintln!(
        "Diese {} Regel(n) werden dem Profil '{profile_name}' in {} hinzugefügt:",
        new.len(),
        cfg_path.display()
    );
    eprintln!("{}", serde_json::to_string_pretty(&new)?);
    eprintln!(
        "Sie verschieben nichts selbst; Pläne brauchen weiterhin deine Freigabe. Neue Regeln heben ein bestehendes Vertrauen (`rules trust`) auf."
    );
    eprint!("Config sichern und Regeln hinzufügen? [y/N] ");
    io::stderr().flush()?;
    let mut answer = String::new();
    io::BufRead::read_line(&mut io::BufReader::new(&mut tty), &mut answer)?;
    if !matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes" | "j" | "ja"
    ) {
        return Err(MacflyError::ApprovalError(
            "Abgebrochen, Config unverändert".to_string(),
        ));
    }
    let raw = fs::read_to_string(&cfg_path)?;
    let mut doc: serde_json::Value = serde_json::from_str(&raw)?;
    let backup = PathBuf::from(format!(
        "{}.bak-{}",
        cfg_path.display(),
        macfly_core::plan::now_unix()
    ));
    fs::copy(&cfg_path, &backup)?;
    let mail = doc
        .get_mut("profiles")
        .and_then(|p| p.get_mut(profile_name))
        .and_then(|p| p.as_object_mut())
        .map(|p| p.entry("mail").or_insert_with(|| serde_json::json!({})))
        .and_then(|m| m.as_object_mut())
        .ok_or_else(|| MacflyError::ConfigError {
            path: cfg_path.display().to_string(),
            detail: format!(
                "Profil '{profile_name}' steht nicht ausdrücklich in der Datei; bitte zuerst anlegen"
            ),
        })?;
    let list = mail
        .entry("rules")
        .or_insert_with(|| serde_json::json!([]))
        .as_array_mut()
        .ok_or_else(|| MacflyError::ConfigError {
            path: cfg_path.display().to_string(),
            detail: "`mail.rules` ist keine Liste".to_string(),
        })?;
    list.extend(new.iter().map(|r| serde_json::to_value(r).expect("rule")));
    fs::write(
        &cfg_path,
        format!("{}\n", serde_json::to_string_pretty(&doc)?),
    )?;
    eprintln!(
        "{} Regel(n) hinzugefügt. Sicherung: {}",
        new.len(),
        backup.display()
    );
    Ok(())
}

/// `macfly mail rules trust`: Regelsatz bestätigen oder Vertrauen entziehen.
fn handle_mail_rules_trust(
    cli: &Cli,
    adapter: &MailAdapter,
    profile_name: &str,
    profile: &macfly_core::config::ProfileConfig,
    max_mails: usize,
    revoke: bool,
) -> Result<(), MacflyError> {
    if revoke {
        let had = mail_trust::revoke(profile_name)?;
        match cli.format {
            OutputFormat::Pretty => println!(
                "{}",
                if had {
                    "Vertrauen entzogen. Jeder Plan braucht wieder deine Freigabe."
                } else {
                    "Es bestand kein Vertrauen."
                }
            ),
            _ => emit_json(
                cli.format,
                &serde_json::json!({ "ok": true, "revoked": had }),
            )?,
        }
        return Ok(());
    }
    if !io::stdin().is_terminal() {
        return Err(MacflyError::ApprovalError(
            "Vertrauen in Regeln erfordert immer ein interaktives Terminal (Schutz gegen Self-Approval durch Agenten oder Skripte)."
                .to_string(),
        ));
    }
    if max_mails == 0 {
        return Err(MacflyError::PlanError(
            "--max-mails muss größer als 0 sein".to_string(),
        ));
    }
    let rules = &profile.mail.rules;
    eprintln!("Prüfe aktuelle Treffer (kann bei großen Postfächern eine Minute dauern) …");
    let out = mail_rules::evaluate(
        adapter,
        profile_name,
        profile,
        DEFAULT_RULES_SCAN_LIMIT,
        false,
        &|_| {},
    )?;
    let hash = mail_trust::rules_hash(profile_name, &profile.mail)?;
    println!(
        "Regelsatz für Profil '{profile_name}' ({} Regeln):",
        rules.len()
    );
    for r in rules {
        let what = [
            (!r.sender_contains.is_empty())
                .then(|| format!("Absender: {}", r.sender_contains.join(", "))),
            (!r.subject_contains.is_empty())
                .then(|| format!("Betreff: {}", r.subject_contains.join(", "))),
            (!r.subject_excludes.is_empty())
                .then(|| format!("außer Betreff: {}", r.subject_excludes.join(", "))),
            r.older_than_days.map(|d| format!("älter als {d} Tage")),
            r.only_read.then(|| "nur gelesene".to_string()),
            r.list_unsubscribe.map(|u| {
                if u {
                    "mit Abmelde-Link (List-Unsubscribe)".to_string()
                } else {
                    "ohne Abmelde-Link".to_string()
                }
            }),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("; ");
        println!(
            "  • {}: {}/{} → {}  [{what}]",
            r.name, r.account, r.mailbox, r.move_to
        );
    }
    let total: usize = out.hits.iter().map(|h| h.messages.len()).sum();
    println!("\nAktuell würden {total} Mails verschoben (Probelauf, nichts geändert).");
    println!(
        "Mit deiner Bestätigung gibt `macfly mail rules run` Pläne aus genau diesem Regelsatz selbst frei und führt sie aus:\n  • nur Verschieben (nichts wird gelöscht, alles lässt sich zurückverschieben)\n  • höchstens {max_mails} Mails je Lauf, größere Pläne warten auf dich\n  • jede Änderung an den Regeln hebt das Vertrauen auf"
    );
    let mut confirmed = false;
    if profile.approval != ApprovalMethod::Code {
        let system = profile.approval == ApprovalMethod::System;
        let reason = format!(
            "macfly: Mail-Regeln vertrauen ({} Regeln, bis {max_mails} Mails je Lauf)",
            rules.len()
        );
        println!(
            "\n{}",
            if system {
                "Bitte am Mac bestätigen …"
            } else {
                "Bitte Touch ID bestätigen …"
            }
        );
        match touch_id::authenticate(&reason, system, 120)? {
            TouchIdResult::Approved => confirmed = true,
            TouchIdResult::Denied => {
                return Err(MacflyError::ApprovalError(
                    "Touch ID abgelehnt, kein Vertrauen gespeichert".to_string(),
                ));
            }
            TouchIdResult::Unavailable => {
                eprintln!("Touch ID nicht verfügbar, Prüfcode wird verwendet.")
            }
        }
    }
    if !confirmed {
        let code: String = hash
            .trim_start_matches("sha256:")
            .chars()
            .take(6)
            .collect::<String>()
            .to_ascii_uppercase();
        print!("\nZum Vertrauen Prüfcode '{code}' eingeben: ");
        io::stdout().flush()?;
        let mut answer = String::new();
        io::stdin().read_line(&mut answer)?;
        if !answer.trim().eq_ignore_ascii_case(&code) {
            return Err(MacflyError::ApprovalError(
                "Ungültiger Bestätigungscode, kein Vertrauen gespeichert".to_string(),
            ));
        }
    }
    mail_trust::save(&mail_trust::MailRulesTrust {
        profile: profile_name.to_string(),
        rules_hash: hash,
        max_mails,
        trusted_at_unix: macfly_core::plan::now_unix(),
    })?;
    println!("Vertrauen gespeichert (bis {max_mails} Mails je Lauf).");
    Ok(())
}

fn handle_calendar(cli: &Cli, action: &CalendarAction) -> Result<(), MacflyError> {
    let (cfg, _, _) = Config::load_or_default(cli.config.as_deref())?;
    let adapter = CalendarAdapter::new(cfg.script_timeout_secs);
    match action {
        CalendarAction::Conflicts { days } => {
            let res = adapter.conflicts(*days)?;
            if !matches!(cli.format, OutputFormat::Pretty) {
                return emit_json(cli.format, &res);
            }
            println!("Überschneidungen ({})", res.overlaps.len());
            for p in &res.overlaps {
                println!(
                    "  {} ↔ {}  ({} min)",
                    p.first.title, p.second.title, -p.gap_minutes
                );
            }
            println!(
                "\nOhne Puffer, unter 15 Minuten Pause ({})",
                res.tight.len()
            );
            for p in &res.tight {
                println!(
                    "  {} → {}  ({} min)",
                    p.first.title, p.second.title, p.gap_minutes
                );
            }
            print_calendar_gaps(&res.unreadable_calendars, &res.unexpanded_series);
            Ok(())
        }
        CalendarAction::List => {
            let calendars = adapter.list()?;
            if !matches!(cli.format, OutputFormat::Pretty) {
                return emit_json(
                    cli.format,
                    &serde_json::json!({ "schema_version": "1.0", "calendars": calendars }),
                );
            }
            for c in &calendars {
                println!(
                    "{} {}{}",
                    if c.default { "*" } else { " " },
                    c.name,
                    if c.writable {
                        ""
                    } else {
                        "  (schreibgeschützt)"
                    }
                );
            }
            Ok(())
        }
        CalendarAction::Add {
            title,
            start,
            end,
            all_day,
            calendar,
            location,
            notes,
            alerts,
            recurrence,
            url,
        } => {
            let (profile_name, profile) = cfg.profile(cli.profile.as_deref())?;
            let store = PlanStore::default_store();
            let proposal = PlanProposal {
                schema_version: "1.0".to_string(),
                summary: Some(format!("Termin '{title}' anlegen")),
                operations: vec![PlanOperation::CalendarCreateEvent(NewEvent {
                    calendar: calendar.clone(),
                    title: title.clone(),
                    start: start.clone(),
                    end: end.clone(),
                    location: location.clone(),
                    notes: notes.clone(),
                    all_day: *all_day,
                    alerts: alerts.clone(),
                    recurrence: recurrence.clone(),
                    url: url.clone(),
                })],
            };
            let plan = store.create(profile_name, profile, proposal, 900)?;
            let plan = adapter.warn_about_duplicates(&store, plan)?;
            emit_plan(cli, profile, &plan)?;
            Ok(())
        }
        CalendarAction::Events {
            days,
            calendar,
            limit,
        } => {
            let res = adapter.events(*days, calendar.as_deref(), *limit)?;
            match cli.format {
                OutputFormat::Pretty => {
                    println!(
                        "Termine (nächste {} Tage: {} angezeigt von {})",
                        res.days, res.returned, res.total_matched
                    );
                    for ev in &res.events {
                        let start = ev
                            .start_at
                            .as_deref()
                            .and_then(|s| s.get(..16))
                            .unwrap_or("?");
                        println!("  • {start}  [{}]  {}", ev.calendar, ev.title);
                    }
                    print_calendar_gaps(&res.unreadable_calendars, &res.unexpanded_series);
                }
                _ => emit_json(cli.format, &res)?,
            }
            Ok(())
        }
        CalendarAction::Export {
            output,
            days,
            calendar,
        } => {
            let res = adapter.events(*days, calendar.as_deref(), 0)?;
            if let Some(parent) = output.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent)?;
            }
            let mut md = format!(
                "---\ntype: \"calendar.export\"\ndays: {}\ncount: {}\n---\n\n# Calendar Events (next {} days)\n\n",
                res.days,
                res.events.len(),
                res.days
            );
            for ev in &res.events {
                let start = ev.start_at.as_deref().unwrap_or("?");
                let loc = ev
                    .location
                    .as_deref()
                    .map(|l| format!(" — *{l}*"))
                    .unwrap_or_default();
                md.push_str(&format!(
                    "- **{}** `[{}]` {}{}\n",
                    start, ev.calendar, ev.title, loc
                ));
            }
            fs::write(output, md)?;
            match cli.format {
                OutputFormat::Pretty => println!(
                    "{} Termin(e) als Markdown exportiert nach: {}",
                    res.events.len(),
                    output.display()
                ),
                _ => emit_json(
                    cli.format,
                    &serde_json::json!({
                        "ok": true,
                        "output": output.display().to_string(),
                        "exported_count": res.events.len(),
                    }),
                )?,
            }
            Ok(())
        }
    }
}

fn handle_reminders(cli: &Cli, action: &RemindersAction) -> Result<(), MacflyError> {
    let (cfg, _, _) = Config::load_or_default(cli.config.as_deref())?;
    let (profile_name, profile) = cfg.profile(cli.profile.as_deref())?;
    let adapter = RemindersAdapter::new(cfg.script_timeout_secs);
    match action {
        RemindersAction::Audit { older_than_days } => {
            let rep = adapter.audit(*older_than_days)?;
            if !matches!(cli.format, OutputFormat::Pretty) {
                return emit_json(cli.format, &rep);
            }
            println!("{} offene Erinnerungen", rep.open);
            println!("\nÜberfällig ({})", rep.overdue.len());
            for r in rep.overdue.iter().take(15) {
                println!("  [{}] {}", r.list, r.title);
            }
            println!("\nOhne Fälligkeitsdatum: {}", rep.without_due_date);
            println!("\nDoppelte Titel ({})", rep.duplicates.len());
            for d in rep.duplicates.iter().take(15) {
                println!("  {}× [{}] {}", d.count, d.list, d.title);
            }
            println!(
                "\nOffen seit mindestens {} Tagen ({})",
                rep.older_than_days,
                rep.old_open.len()
            );
            for r in rep.old_open.iter().take(15) {
                println!("  [{}] {}", r.list, r.title);
            }
            println!("\nLeere Listen ({})", rep.empty_lists.len());
            for l in &rep.empty_lists {
                println!("  {l}");
            }
            Ok(())
        }
        RemindersAction::List {
            list,
            overdue,
            limit,
        } => {
            let res = adapter.list(list.as_deref(), *overdue, *limit)?;
            match cli.format {
                OutputFormat::Pretty => {
                    println!(
                        "Offene Erinnerungen ({} angezeigt von {})",
                        res.returned, res.total_matched
                    );
                    for r in &res.reminders {
                        let flag = if r.overdue { "!" } else { " " };
                        let due = r
                            .due_at
                            .as_deref()
                            .and_then(|s| s.get(..10))
                            .unwrap_or("----------");
                        println!("  {flag} {due}  [{}]  {}", r.list, r.title);
                    }
                }
                _ => emit_json(cli.format, &res)?,
            }
            Ok(())
        }
        RemindersAction::Export {
            output,
            list,
            overdue,
        } => {
            let res = adapter.list(list.as_deref(), *overdue, 0)?;
            if let Some(parent) = output.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent)?;
            }
            let mut md = format!(
                "---\ntype: \"reminders.export\"\ncount: {}\n---\n\n# Open Reminders\n\n",
                res.reminders.len()
            );
            for r in &res.reminders {
                let due = r
                    .due_at
                    .as_deref()
                    // Mit Uhrzeit, außer bei ganztägigen (Mitternacht).
                    .and_then(|s| {
                        s.get(
                            ..if s.get(11..16) == Some("00:00") {
                                10
                            } else {
                                16
                            },
                        )
                    })
                    .map(|d| format!(" *(due: {d})*"))
                    .unwrap_or_default();
                md.push_str(&format!("- [ ] `[{}]` {}{}\n", r.list, r.title, due));
            }
            fs::write(output, md)?;
            match cli.format {
                OutputFormat::Pretty => println!(
                    "{} Erinnerung(en) als Markdown-Checkliste exportiert nach: {}",
                    res.reminders.len(),
                    output.display()
                ),
                _ => emit_json(
                    cli.format,
                    &serde_json::json!({
                        "ok": true,
                        "output": output.display().to_string(),
                        "exported_count": res.reminders.len(),
                    }),
                )?,
            }
            Ok(())
        }
        RemindersAction::Import { input, list } => {
            let files = collect_import_files(input, false, is_supported_reminder_file)?;
            if files.is_empty() {
                return Err(MacflyError::PlanError(format!(
                    "Keine unterstützten Dateien (.md, .txt, .json, .jsonl, .csv) gefunden unter {}",
                    input.display()
                )));
            }
            let mut operations = Vec::new();
            for path in &files {
                let raw = fs::read_to_string(path)?;
                let items = parse_reminders_from_str(path, &raw)?;
                for item in items {
                    operations.push(PlanOperation::RemindersCreate(NewReminder {
                        list: item.list_override.or_else(|| list.clone()),
                        title: item.title,
                        notes: item.notes,
                        due: item.due,
                        ..Default::default()
                    }));
                }
            }
            if operations.is_empty() {
                return Err(MacflyError::PlanError(format!(
                    "Keine importierbaren Aufgaben gefunden in {}",
                    input.display()
                )));
            }
            let store = PlanStore::default_store();
            let proposal = PlanProposal {
                schema_version: "1.0".to_string(),
                summary: Some(format!(
                    "Reminders-Import: {} Aufgabe(n) aus {}",
                    operations.len(),
                    input.display()
                )),
                operations,
            };
            let plan = store.create(profile_name, profile, proposal, 900)?;
            emit_plan(cli, profile, &plan)?;
            Ok(())
        }
    }
}

fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

fn handle_hygiene(cli: &Cli, action: &HygieneAction) -> Result<(), MacflyError> {
    let (cfg, _, _) = Config::load_or_default(cli.config.as_deref())?;
    let (profile_name, profile) = cfg.profile(cli.profile.as_deref())?;
    match action {
        HygieneAction::Audit {
            dirs,
            older_than_days,
            min_size_mb,
        } => {
            let rep = HygieneAdapter::new(cfg.script_timeout_secs).audit(
                profile,
                dirs,
                *older_than_days,
                *min_size_mb,
            )?;
            if !matches!(cli.format, OutputFormat::Pretty) {
                return emit_json(cli.format, &rep);
            }
            println!("Geprüft: {}", rep.roots.join(", "));
            let sections = [
                (
                    format!("Seit {} Tagen unbenutzt", rep.older_than_days),
                    &rep.stale,
                ),
                (format!("Größer als {} MB", rep.min_size_mb), &rep.large),
                ("Build-Artefakte".to_string(), &rep.artifacts),
            ];
            for (title, items) in sections {
                println!("\n{title} ({})", items.len());
                for i in items.iter().take(15) {
                    println!(
                        "  {:>9}  {:>4} T  {}",
                        human_size(i.size_bytes),
                        i.last_used_days,
                        i.path
                    );
                }
                if items.len() > 15 {
                    println!(
                        "  … und {} weitere (--format json zeigt alle)",
                        items.len() - 15
                    );
                }
            }
            println!(
                "\nAlt: {}, Build-Artefakte: {}. Aufräumen: macfly hygiene trash <pfad>…",
                human_size(rep.stale_bytes),
                human_size(rep.artifact_bytes)
            );
            Ok(())
        }
        HygieneAction::Trash { paths, label } => {
            let store = PlanStore::default_store();
            let proposal = PlanProposal {
                schema_version: "1.0".to_string(),
                summary: Some(format!("{} Objekt(e) in den Papierkorb", paths.len())),
                operations: vec![PlanOperation::FilesTrash {
                    paths: paths.clone(),
                    label: label.clone(),
                }],
            };
            let plan = store.create(profile_name, profile, proposal, 900)?;
            emit_plan(cli, profile, &plan)?;
            Ok(())
        }
    }
}

fn handle_index(cli: &Cli, action: &IndexAction) -> Result<(), MacflyError> {
    let (cfg, _, _) = Config::load_or_default(cli.config.as_deref())?;
    let (profile_name, profile) = cfg.profile(cli.profile.as_deref())?;
    let path = index_path(&data_dir(), profile_name);
    // Bis 0.14 gab es einen gemeinsamen Index für alle Profile; er wird nicht mehr gelesen.
    let _ = fs::remove_file(data_dir().join("index.sqlite"));
    let mut index = SearchIndex::open(&path)?;
    let pretty = matches!(cli.format, OutputFormat::Pretty);
    match action {
        IndexAction::Update {
            notes,
            mail,
            account,
            mailbox,
            limit,
        } => {
            let both = !*notes && !*mail;
            let mut reports = Vec::new();
            let progress = |label: &'static str| {
                move |done: usize, total: usize| {
                    if pretty {
                        eprint!("\r{label}: {done}/{total}");
                        if done == total {
                            eprintln!();
                        }
                    }
                }
            };
            if both || *notes {
                let adapter = NotesAdapter::new(cfg.script_timeout_secs);
                reports.push(index.update_notes(
                    &adapter,
                    profile_name,
                    profile,
                    progress("notes"),
                )?);
            }
            if both || *mail {
                let adapter = MailAdapter::new(cfg.script_timeout_secs);
                reports.push(index.update_mail(
                    &adapter,
                    profile_name,
                    profile,
                    &ListMailQuery {
                        account: account.clone(),
                        mailbox: Some(mailbox.clone()),
                        unread_only: false,
                        query: None,
                        limit: *limit,
                        scan_limit: *limit,
                        with_unsubscribe: false,
                    },
                    progress("mail"),
                )?);
            }
            if pretty {
                for r in &reports {
                    println!(
                        "{}: {} neu/geändert, {} unverändert, {} entfernt, {} übersprungen",
                        r.source, r.added, r.unchanged, r.removed, r.skipped
                    );
                }
                Ok(())
            } else {
                emit_json(cli.format, &reports)
            }
        }
        IndexAction::Search {
            query,
            source,
            limit,
        } => {
            let hits = index.search(profile, query, source.as_deref(), *limit)?;
            if pretty {
                if hits.is_empty() {
                    println!("Keine Treffer.");
                }
                for h in &hits {
                    println!("[{}] {}  ({})", h.source, h.title, h.container);
                    println!("    {}", h.snippet);
                    println!("    {}", h.id);
                }
                Ok(())
            } else {
                emit_json(cli.format, &hits)
            }
        }
        IndexAction::Status => {
            let st = index.status(&path)?;
            if pretty {
                println!("Datei:     {} ({} Bytes)", st.path, st.size_bytes);
                println!("Notizen:   {}", st.notes);
                println!("Mails:     {}", st.mail);
                println!(
                    "Stand:     {}",
                    st.last_updated.as_deref().unwrap_or("(leer)")
                );
                Ok(())
            } else {
                emit_json(cli.format, &st)
            }
        }
        IndexAction::Clear => {
            index.clear()?;
            if pretty {
                println!("Index geleert.");
            }
            Ok(())
        }
    }
}

fn handle_music(cli: &Cli, action: &MusicAction) -> Result<(), MacflyError> {
    let (cfg, _, _) = Config::load_or_default(cli.config.as_deref())?;
    let (profile_name, profile) = cfg.profile(cli.profile.as_deref())?;
    let adapter = MusicAdapter::new(cfg.script_timeout_secs);
    match action {
        MusicAction::Playlists => {
            let res = adapter.playlists()?;
            match cli.format {
                OutputFormat::Pretty => ui::render_music_playlists(&res, cli.color.into()),
                _ => emit_json(cli.format, &res)?,
            }
            Ok(())
        }
        MusicAction::Tracks { playlist, limit } => {
            let res = adapter.tracks(playlist.as_deref(), *limit)?;
            match cli.format {
                OutputFormat::Pretty => ui::render_music_tracks(&res, cli.color.into()),
                _ => emit_json(cli.format, &res)?,
            }
            Ok(())
        }
        MusicAction::Stats {
            top,
            stale_days,
            csv,
        } => {
            let res = adapter.stats(*top, *stale_days)?;
            if let Some(path) = csv {
                write_music_csv(path, &res.all)?;
            }
            match cli.format {
                OutputFormat::Pretty => ui::render_music_stats(&res, *stale_days, cli.color.into()),
                _ => emit_json(cli.format, &res)?,
            }
            Ok(())
        }
        MusicAction::Add {
            playlist,
            allow_existing,
            track_ids,
        } => {
            let store = PlanStore::default_store();
            let proposal = PlanProposal {
                schema_version: "1.0".to_string(),
                summary: Some(format!(
                    "{} Titel zur Playlist '{playlist}'",
                    track_ids.len()
                )),
                operations: vec![PlanOperation::MusicPlaylistAdd {
                    playlist: playlist.clone(),
                    track_ids: track_ids.clone(),
                    allow_existing: *allow_existing,
                }],
            };
            let plan = store.create(profile_name, profile, proposal, 900)?;
            emit_plan(cli, profile, &plan)?;
            Ok(())
        }
    }
}

fn write_music_csv(
    path: &std::path::Path,
    tracks: &[macfly_adapters::music::MusicTrackStat],
) -> Result<(), MacflyError> {
    fn q(s: &str) -> String {
        format!("\"{}\"", s.replace('"', "\"\""))
    }
    let mut out = String::from(
        "id,title,artist,album,genre,played_count,skipped_count,last_played,added_at,rating,duration_secs\n",
    );
    for t in tracks {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{}\n",
            t.id,
            q(&t.title),
            q(&t.artist),
            q(&t.album),
            q(&t.genre),
            t.played_count,
            t.skipped_count,
            t.last_played.as_deref().unwrap_or(""),
            t.added_at.as_deref().unwrap_or(""),
            t.rating,
            t.duration_secs
        ));
    }
    fs::write(path, out)?;
    Ok(())
}

fn handle_shortcuts(cli: &Cli, action: &ShortcutsAction) -> Result<(), MacflyError> {
    let (cfg, _, _) = Config::load_or_default(cli.config.as_deref())?;
    let (profile_name, profile) = cfg.profile(cli.profile.as_deref())?;
    let adapter = ShortcutsAdapter::new(cfg.script_timeout_secs);
    match action {
        ShortcutsAction::List => {
            let res = adapter.list(profile_name, profile)?;
            match cli.format {
                OutputFormat::Pretty => ui::render_shortcuts_list(&res, cli.color.into()),
                _ => emit_json(cli.format, &res)?,
            }
            Ok(())
        }
    }
}

fn handle_contacts(cli: &Cli, action: &ContactsAction) -> Result<(), MacflyError> {
    let (cfg, _, _) = Config::load_or_default(cli.config.as_deref())?;
    let adapter = ContactsAdapter::new(cfg.script_timeout_secs);
    match action {
        ContactsAction::List { limit } => {
            let res = adapter.list(None, *limit)?;
            print_contacts_list(cli.format, &res)
        }
        ContactsAction::Search { query, limit } => {
            let res = adapter.list(Some(query), *limit)?;
            print_contacts_list(cli.format, &res)
        }
        ContactsAction::Audit { details } => {
            let rep = adapter.audit()?;
            match cli.format {
                OutputFormat::Pretty => ui::render_contacts_audit(&rep, *details, cli.color.into()),
                _ => emit_json(cli.format, &rep)?,
            }
            Ok(())
        }
        ContactsAction::Export {
            output,
            query,
            limit,
        } => {
            let res = adapter.list(query.as_deref(), *limit)?;
            fs::create_dir_all(output)?;
            let mut exported_files = Vec::new();
            let mut used_paths = std::collections::HashSet::new();
            for c in &res.contacts {
                let fname = format!("{}.md", sanitize_filename(&c.name));
                let file_path = output.join(fname);
                let file_path = unique_export_path(file_path, &mut used_paths);
                let md = format!(
                    "---\nname: {:?}\norganization: {:?}\nemails: {:?}\nphones: {:?}\nid: {:?}\n---\n\n# {}\n",
                    c.name,
                    c.organization.clone().unwrap_or_default(),
                    c.emails,
                    c.phones,
                    c.id,
                    c.name
                );
                fs::write(&file_path, md)?;
                exported_files.push(file_path.display().to_string());
            }
            match cli.format {
                OutputFormat::Pretty => {
                    println!(
                        "{} Kontakt(e) als Markdown exportiert nach: {}",
                        exported_files.len(),
                        output.display()
                    );
                }
                _ => emit_json(
                    cli.format,
                    &serde_json::json!({
                        "ok": true,
                        "output_dir": output.display().to_string(),
                        "exported_count": exported_files.len(),
                        "files": exported_files,
                    }),
                )?,
            }
            Ok(())
        }
    }
}

fn print_contacts_list(
    format: OutputFormat,
    res: &macfly_core::model::ContactsListResult,
) -> Result<(), MacflyError> {
    match format {
        OutputFormat::Pretty => {
            println!(
                "Kontakte: {} angezeigt (von {} Treffern)",
                res.returned, res.total_matched
            );
            println!();
            for c in &res.contacts {
                let org = c
                    .organization
                    .as_deref()
                    .map(|o| format!(" ({o})"))
                    .unwrap_or_default();
                let mail = c.emails.first().map(String::as_str).unwrap_or("—");
                let phone = c.phones.first().map(String::as_str).unwrap_or("—");
                println!("  • {}{}  |  {}  |  {}", c.name, org, mail, phone);
            }
        }
        _ => emit_json(format, res)?,
    }
    Ok(())
}

fn handle_context(cli: &Cli, action: &ContextAction) -> Result<(), MacflyError> {
    let (cfg, _, _) = Config::load_or_default(cli.config.as_deref())?;
    let (profile_name, profile) = cfg.profile(cli.profile.as_deref())?;

    match action {
        ContextAction::DailyBrief {
            mail_limit,
            notes_limit,
        } => {
            let brief = build_daily_brief(
                profile_name,
                profile,
                cfg.script_timeout_secs,
                *mail_limit,
                *notes_limit,
            );
            match cli.format {
                OutputFormat::Pretty => ui::render_daily_brief(&brief, cli.color.into()),
                _ => emit_json(cli.format, &brief)?,
            }
            Ok(())
        }
        ContextAction::Person { query, limit } => {
            let ctx = build_person_context(
                profile_name,
                profile,
                cfg.script_timeout_secs,
                query,
                *limit,
            );
            match cli.format {
                OutputFormat::Pretty => ui::render_person_context(&ctx, cli.color.into()),
                _ => emit_json(cli.format, &ctx)?,
            }
            Ok(())
        }
        ContextAction::MeetingPrep {
            query,
            create_note,
            folder,
        } => {
            let prep = build_meeting_prep(
                profile_name,
                profile,
                cfg.script_timeout_secs,
                query.as_deref(),
            );
            if *create_note {
                let title = format!("Meeting Prep: {}", prep.query);
                let mut lines = Vec::new();
                if let Some(ev) = &prep.target_event {
                    lines.push(format!(
                        "Termin: {} ({})",
                        ev.title,
                        ev.start_at.as_deref().unwrap_or("?")
                    ));
                }
                if !prep.related_contacts.is_empty() {
                    lines.push("\nKontakte:".to_string());
                    for c in &prep.related_contacts {
                        lines.push(format!("• {} ({})", c.name, c.emails.join(", ")));
                    }
                }
                if !prep.related_mails.is_empty() {
                    lines.push("\nLetzte E-Mails:".to_string());
                    for m in &prep.related_mails {
                        lines.push(format!("• {} — {}", m.subject, m.sender));
                    }
                }
                if !prep.related_notes.is_empty() {
                    lines.push("\nVerwandte Notizen:".to_string());
                    for n in &prep.related_notes {
                        lines.push(format!("• [{}] {}", n.folder_path, n.title));
                    }
                }
                let store = PlanStore::default_store();
                let proposal = PlanProposal {
                    schema_version: "1.0".to_string(),
                    summary: Some(format!("Meeting-Prep-Notiz '{}' anlegen", title)),
                    operations: vec![PlanOperation::NotesCreate {
                        account: None,
                        folder: folder.clone(),
                        title,
                        body: lines.join("\n"),
                    }],
                };
                let plan = store.create(profile_name, profile, proposal, 900)?;
                emit_plan(cli, profile, &plan)?;
            } else {
                match cli.format {
                    OutputFormat::Pretty => ui::render_meeting_prep(&prep, cli.color.into()),
                    _ => emit_json(cli.format, &prep)?,
                }
            }
            Ok(())
        }
        ContextAction::WeeklyReview => {
            let rev = build_weekly_review(profile_name, profile, cfg.script_timeout_secs);
            match cli.format {
                OutputFormat::Pretty => ui::render_weekly_review(&rev, cli.color.into()),
                _ => emit_json(cli.format, &rev)?,
            }
            Ok(())
        }
    }
}

fn handle_report(cli: &Cli, action: &ReportAction) -> Result<(), MacflyError> {
    let (cfg, _, _) = Config::load_or_default(cli.config.as_deref())?;
    let (profile_name, profile) = cfg.profile(cli.profile.as_deref())?;

    if let ReportAction::DailyBrief { output } | ReportAction::WeeklyReview { output } = action
        && output
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("md"))
    {
        return Err(MacflyError::PlanError(
            "Markdown gibt es nur für `report person`; hier bitte `.typ` oder `.pdf` angeben"
                .to_string(),
        ));
    }

    let (output, typst_src, md_src) = match action {
        ReportAction::Person { query, output } => {
            let ctx =
                build_person_context(profile_name, profile, cfg.script_timeout_secs, query, 15);
            (
                output,
                person_context_to_typst(&ctx),
                Some(person_context_to_markdown(&ctx)),
            )
        }
        ReportAction::DailyBrief { output } => {
            let brief = build_daily_brief(profile_name, profile, cfg.script_timeout_secs, 15, 15);
            (output, daily_brief_to_typst(&brief), None)
        }
        ReportAction::WeeklyReview { output } => {
            let rev = build_weekly_review(profile_name, profile, cfg.script_timeout_secs);
            (output, weekly_review_to_typst(&rev), None)
        }
    };

    if let Some(parent) = output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }

    let ext = output
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if ext == "md" {
        let content = md_src.unwrap_or(typst_src);
        fs::write(output, content)?;
    } else if ext == "pdf" {
        let typ_path = output.with_extension("typ");
        fs::write(&typ_path, &typst_src)?;
        let status = Command::new("typst")
            .arg("compile")
            .arg(&typ_path)
            .arg(output)
            .status()
            .map_err(|e| {
                MacflyError::ScriptError(format!(
                    "Typst-Quelltext wurde unter {} gespeichert, aber `typst compile` konnte nicht ausgeführt werden ({e}). Nutze `.typ` für renderreport/typst.",
                    typ_path.display()
                ))
            })?;
        if !status.success() {
            return Err(MacflyError::ScriptError(format!(
                "`typst compile` fehlgeschlagen (Status {status})"
            )));
        }
    } else {
        fs::write(output, typst_src)?;
    }

    match cli.format {
        OutputFormat::Pretty => println!("Dossier/Report geschrieben nach: {}", output.display()),
        _ => emit_json(
            cli.format,
            &serde_json::json!({ "ok": true, "output": output.display().to_string() }),
        )?,
    }
    Ok(())
}

fn handle_skill(cli: &Cli, action: &SkillAction) -> Result<(), MacflyError> {
    let (cfg, _, _) = Config::load_or_default(cli.config.as_deref())?;
    let (profile_name, _) = cfg.profile(cli.profile.as_deref())?;
    match action {
        SkillAction::Show => {
            print!("{}", render_agent_skill_markdown(profile_name));
            Ok(())
        }
        SkillAction::Export { output } => {
            let written = export_skill_file(output, profile_name)?;
            match cli.format {
                OutputFormat::Pretty => {
                    println!("Agent-Skill exportiert nach: {}", written.display())
                }
                _ => emit_json(
                    cli.format,
                    &serde_json::json!({ "ok": true, "path": written.display().to_string() }),
                )?,
            }
            Ok(())
        }
    }
}

/// `launchctl load` endet auch bei Fehlern mit 0 und meldet sie nur als Text.
fn launchctl_load(plist_path: &std::path::Path) -> Result<(), MacflyError> {
    let out = Command::new("launchctl")
        .arg("load")
        .arg(plist_path)
        .output()?;
    let message = String::from_utf8_lossy(&out.stderr).trim().to_string();
    if out.status.success() && message.is_empty() {
        return Ok(());
    }
    Err(MacflyError::ScriptError(format!(
        "Zeitplan geschrieben ({}), aber nicht aktiviert: {}",
        plist_path.display(),
        if message.is_empty() {
            format!("launchctl endete mit {}", out.status)
        } else {
            message
        }
    )))
}

fn handle_schedule(cli: &Cli, action: &ScheduleAction) -> Result<(), MacflyError> {
    let (cfg, _, _) = Config::load_or_default(cli.config.as_deref())?;
    let (profile_name, _) = cfg.profile(cli.profile.as_deref())?;

    match action {
        ScheduleAction::List => {
            let jobs = list_installed_jobs()?;
            match cli.format {
                OutputFormat::Pretty => {
                    if jobs.is_empty() {
                        println!("Keine MacFly LaunchAgents installiert.");
                    } else {
                        println!("Installierte MacFly LaunchAgents ({}):", jobs.len());
                        for j in &jobs {
                            println!("  • {} ({}) → {}", j.name, j.label, j.plist_path);
                        }
                    }
                }
                _ => emit_json(cli.format, &jobs)?,
            }
            Ok(())
        }
        ScheduleAction::Install {
            name,
            task,
            hour,
            minute,
            dry_run,
        } => {
            if *hour > 23 || *minute > 59 {
                return Err(MacflyError::PlanError(
                    "Ungültige Uhrzeit (hour 0..23, minute 0..59)".to_string(),
                ));
            }
            let label = job_label(name);
            let bin_path = std::env::current_exe()
                .unwrap_or_else(|_| PathBuf::from("macfly"))
                .display()
                .to_string();
            let task_args: Vec<String> = match task {
                ScheduleTask::DailyBrief => vec![
                    "--profile".to_string(),
                    profile_name.to_string(),
                    "--format".to_string(),
                    "json".to_string(),
                    "context".to_string(),
                    "daily-brief".to_string(),
                ],
                ScheduleTask::WeeklyReview => vec![
                    "--profile".to_string(),
                    profile_name.to_string(),
                    "--format".to_string(),
                    "json".to_string(),
                    "context".to_string(),
                    "weekly-review".to_string(),
                ],
                ScheduleTask::MailTriage => vec![
                    "--profile".to_string(),
                    profile_name.to_string(),
                    "--format".to_string(),
                    "json".to_string(),
                    "mail".to_string(),
                    "rules".to_string(),
                    "run".to_string(),
                    "--notify".to_string(),
                ],
                ScheduleTask::NotesAudit => vec![
                    "--profile".to_string(),
                    profile_name.to_string(),
                    "--format".to_string(),
                    "json".to_string(),
                    "notes".to_string(),
                    "audit".to_string(),
                ],
            };
            // Eine eigene Config gilt auch für den geplanten Lauf; launchd kennt kein aktuelles Verzeichnis.
            let mut args = Vec::new();
            if let Some(config) = &cli.config {
                args.push("--config".to_string());
                args.push(std::path::absolute(config)?.display().to_string());
            }
            args.extend(task_args);
            let log_dir = data_dir().join("logs");
            fs::create_dir_all(&log_dir)?;
            let xml = render_launchd_plist(
                &label,
                &bin_path,
                &args,
                *hour,
                *minute,
                &log_dir.display().to_string(),
            );

            if *dry_run {
                print!("{xml}");
                return Ok(());
            }

            let agents_dir = launch_agents_dir()?;
            fs::create_dir_all(&agents_dir)?;
            let plist_path = agents_dir.join(format!("{label}.plist"));
            fs::write(&plist_path, xml)?;
            let _ = Command::new("launchctl")
                .arg("unload")
                .arg(&plist_path)
                .output();
            launchctl_load(&plist_path)?;

            match cli.format {
                OutputFormat::Pretty => println!(
                    "LaunchAgent '{}' installiert ({:02}:{:02} Uhr): {}",
                    label,
                    hour,
                    minute,
                    plist_path.display()
                ),
                _ => emit_json(
                    cli.format,
                    &serde_json::json!({
                        "ok": true,
                        "label": label,
                        "plist_path": plist_path.display().to_string(),
                    }),
                )?,
            }
            Ok(())
        }
        ScheduleAction::Remove { name } => {
            let label = job_label(name);
            let plist_path = launch_agents_dir()?.join(format!("{label}.plist"));
            if !plist_path.exists() {
                return Err(MacflyError::NotFound(format!(
                    "LaunchAgent '{}' nicht gefunden",
                    plist_path.display()
                )));
            }
            let _ = Command::new("launchctl")
                .arg("unload")
                .arg(&plist_path)
                .output();
            fs::remove_file(&plist_path)?;
            match cli.format {
                OutputFormat::Pretty => println!("LaunchAgent '{}' entfernt.", label),
                _ => emit_json(
                    cli.format,
                    &serde_json::json!({ "ok": true, "removed": label }),
                )?,
            }
            Ok(())
        }
    }
}

fn handle_history(cli: &Cli, limit: usize) -> Result<(), MacflyError> {
    let journal = AuditJournal::default_journal();
    let entries = journal.recent(limit)?;
    match cli.format {
        OutputFormat::Pretty => {
            if entries.is_empty() {
                println!("Audit-Journal ist noch leer.");
            } else {
                for e in &entries {
                    println!(
                        "  {}  [{}]  {} ({} Ops)",
                        e.timestamp_unix, e.status, e.plan_id, e.operations_count
                    );
                    for d in &e.details {
                        println!("      - {d}");
                    }
                }
            }
        }
        _ => emit_json(cli.format, &entries)?,
    }
    Ok(())
}

fn print_notes_list(
    format: OutputFormat,
    res: &macfly_adapters::notes::NotesListResult,
) -> Result<(), MacflyError> {
    match format {
        OutputFormat::Pretty => {
            println!(
                "Notizen: {} angezeigt (von {} Treffern, Profil: {})",
                res.returned, res.total_matched, res.profile
            );
            println!();
            for n in &res.notes {
                let date = n
                    .modified_at
                    .as_deref()
                    .and_then(|s| s.get(..10))
                    .unwrap_or("----------");
                let folder_disp = if n.folder_path.is_empty() {
                    &n.folder
                } else {
                    &n.folder_path
                };
                println!("  {date}  [{}/{}]  {}", n.account, folder_disp, n.title);
                println!("              id: {}", n.id);
            }
        }
        _ => emit_json(format, res)?,
    }
    Ok(())
}

fn print_mail_list(
    format: OutputFormat,
    res: &macfly_adapters::mail::MailListResult,
) -> Result<(), MacflyError> {
    match format {
        OutputFormat::Pretty => {
            println!(
                "E-Mails: {} angezeigt (von {} Treffern, Profil: {})",
                res.returned, res.total_matched, res.profile
            );
            if !res.unreadable_mailboxes.is_empty() {
                println!("Nicht lesbar: {}", res.unreadable_mailboxes.join(", "));
            }
            println!();
            for m in &res.messages {
                let date = m
                    .date_received
                    .as_deref()
                    .and_then(|s| s.get(..10))
                    .unwrap_or("----------");
                let marker = if m.read { " " } else { "*" };
                println!(
                    "  {marker} {date}  [{}/{}]  {}",
                    m.account, m.mailbox, m.subject
                );
                println!(
                    "              von: {}  |  local_id: {}",
                    m.sender, m.local_id
                );
            }
        }
        _ => emit_json(format, res)?,
    }
    Ok(())
}

fn unique_export_path(path: PathBuf, used: &mut std::collections::HashSet<String>) -> PathBuf {
    let mut candidate = path.clone();
    let mut suffix = 2;
    while !used.insert(candidate.to_string_lossy().to_lowercase()) {
        let stem = path.file_stem().unwrap().to_string_lossy();
        candidate = path.with_file_name(format!("{stem}-{suffix}.md"));
        suffix += 1;
    }
    candidate
}

fn sanitize_filename(input: &str) -> String {
    let cleaned: String = input
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\n' | '\r' => '-',
            _ => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "untitled".to_string()
    } else {
        trimmed.chars().take(80).collect()
    }
}

fn collect_import_files(
    input: &std::path::Path,
    recursive: bool,
    predicate: fn(&std::path::Path) -> bool,
) -> Result<Vec<PathBuf>, MacflyError> {
    if input.is_file() {
        return Ok(vec![input.to_path_buf()]);
    }
    if !input.is_dir() {
        return Err(MacflyError::NotFound(format!(
            "Import-Pfad existiert nicht: {}",
            input.display()
        )));
    }
    let mut out = Vec::new();
    collect_files_rec(input, recursive, predicate, &mut out)?;
    out.sort();
    Ok(out)
}

fn collect_files_rec(
    dir: &std::path::Path,
    recursive: bool,
    predicate: fn(&std::path::Path) -> bool,
    out: &mut Vec<PathBuf>,
) -> Result<(), MacflyError> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_file() && predicate(&path) {
            out.push(path);
        } else if recursive && path.is_dir() {
            collect_files_rec(&path, true, predicate, out)?;
        }
    }
    Ok(())
}

/// Datum im Format JJJJ-MM-TT (nur die Form wird geprüft; Photos liest es als Datum).
fn validate_since(since: Option<&str>) -> Result<(), MacflyError> {
    if let Some(d) = since {
        let b = d.as_bytes();
        let ok = b.len() == 10
            && b.iter().enumerate().all(|(i, c)| match i {
                4 | 7 => *c == b'-',
                _ => c.is_ascii_digit(),
            });
        if !ok {
            return Err(MacflyError::PlanError(format!(
                "`--since` erwartet JJJJ-MM-TT, bekam '{d}'"
            )));
        }
    }
    Ok(())
}

fn handle_photos(cli: &Cli, action: &PhotosAction) -> Result<(), MacflyError> {
    let (cfg, _, _) = Config::load_or_default(cli.config.as_deref())?;
    let (profile_name, profile) = cfg.profile(cli.profile.as_deref())?;
    let adapter = PhotosAdapter::new(cfg.script_timeout_secs);

    match action {
        PhotosAction::Import {
            from,
            album,
            recursive,
        } => {
            let prev = adapter.import_preview(profile, from, *recursive)?;
            if matches!(cli.format, OutputFormat::Pretty) {
                println!(
                    "{} Datei(en), {} — {}",
                    prev.files,
                    human_size(prev.total_bytes),
                    prev.source
                );
                for (ext, n) in &prev.by_extension {
                    println!("  {n:>5}  .{ext}");
                }
                println!(
                    "Aufnahmedatum eingebettet: {} · fehlt: {} · mit .xmp daneben: {}",
                    prev.with_capture_date, prev.without_capture_date, prev.with_xmp_sidecar
                );
                for w in &prev.warnings {
                    println!("  ! {w}");
                }
                println!();
            }
            if prev.files == 0 {
                return Err(MacflyError::PlanError(
                    "Keine importierbaren Dateien gefunden".to_string(),
                ));
            }
            let store = PlanStore::default_store();
            let proposal = PlanProposal {
                schema_version: "1.0".to_string(),
                summary: Some(format!("{} Datei(en) in Fotos importieren", prev.files)),
                operations: vec![PlanOperation::PhotosImport {
                    source_dir: from.clone(),
                    album: album.clone(),
                    recursive: *recursive,
                }],
            };
            let plan = store.create(profile_name, profile, proposal, 900)?;
            emit_plan(cli, profile, &plan)?;
            Ok(())
        }
        PhotosAction::Albums => {
            let res = adapter.albums()?;
            match cli.format {
                OutputFormat::Pretty => {
                    println!("Alben ({}):", res.total_albums);
                    for a in &res.albums {
                        println!("  {} ({})", a.name, a.count);
                    }
                }
                _ => emit_json(cli.format, &res)?,
            }
            Ok(())
        }
        PhotosAction::List {
            album,
            keyword,
            since,
            limit,
        } => {
            validate_since(since.as_deref())?;
            let res = adapter.list(
                profile,
                album.as_deref(),
                keyword.as_deref(),
                since.as_deref(),
                *limit,
            )?;
            match cli.format {
                OutputFormat::Pretty => {
                    println!("{} von {} Treffern:", res.returned, res.total_matched);
                    for p in &res.items {
                        println!(
                            "  {}  {}  {}{}",
                            p.date.as_deref().unwrap_or("(ohne Datum)"),
                            p.filename,
                            p.title.as_deref().unwrap_or(""),
                            if p.keywords.is_empty() {
                                String::new()
                            } else {
                                format!("  [{}]", p.keywords.join(", "))
                            }
                        );
                    }
                }
                _ => emit_json(cli.format, &res)?,
            }
            Ok(())
        }
        PhotosAction::Export {
            to,
            album,
            keyword,
            since,
            ids,
            limit,
            originals,
            sidecar,
            convert,
            max_size,
            quality,
        } => {
            validate_since(since.as_deref())?;
            if convert.is_none() && (max_size.is_some() || quality.is_some()) {
                return Err(MacflyError::PlanError(
                    "`--max-size` und `--quality` brauchen `--convert`".to_string(),
                ));
            }
            let (media_ids, label) = if !ids.is_empty() {
                (ids.clone(), Lang::detect().t("Einzelauswahl", "Selection"))
            } else {
                if album.is_none() && keyword.is_none() && since.is_none() {
                    return Err(MacflyError::PlanError(
                        "Bitte die Auswahl eingrenzen: `--album`, `--keyword`, `--since` oder `--id` (kein versehentlicher Export der ganzen Mediathek)."
                            .to_string(),
                    ));
                }
                let res = adapter.list(
                    profile,
                    album.as_deref(),
                    keyword.as_deref(),
                    since.as_deref(),
                    *limit,
                )?;
                if res.items.is_empty() {
                    return Err(MacflyError::PlanError(
                        "Keine passenden Fotos gefunden".to_string(),
                    ));
                }
                let label = match album {
                    Some(a) => format!("Album '{a}'"),
                    None => Lang::detect().t("Mediathek, gefiltert", "filtered library"),
                };
                (res.items.into_iter().map(|i| i.id).collect(), label)
            };

            let count = media_ids.len();
            let store = PlanStore::default_store();
            let proposal = PlanProposal {
                schema_version: "1.0".to_string(),
                summary: Some(match Lang::detect() {
                    Lang::De => format!("{count} Foto(s) exportieren nach '{to}'"),
                    Lang::En => format!("Export {count} photo(s) to '{to}'"),
                }),
                operations: vec![PlanOperation::PhotosExport {
                    media_ids,
                    destination: to.clone(),
                    originals: *originals,
                    sidecar: (*sidecar).into(),
                    convert: convert.map(|c| PhotoConvert {
                        format: c.into(),
                        max_size: *max_size,
                        quality: *quality,
                    }),
                    label: Some(label),
                }],
            };
            let plan = store.create(profile_name, profile, proposal, 900)?;
            emit_plan(cli, profile, &plan)?;
            Ok(())
        }
    }
}

fn handle_safari(cli: &Cli, action: &SafariAction) -> Result<(), MacflyError> {
    let (cfg, _, _) = Config::load_or_default(cli.config.as_deref())?;
    let (profile_name, profile) = cfg.profile(cli.profile.as_deref())?;
    let adapter = SafariAdapter::new(cfg.script_timeout_secs);

    match action {
        SafariAction::Tabs { query } => {
            let res = adapter.tabs(query.as_deref())?;
            match cli.format {
                OutputFormat::Pretty => {
                    println!("Offene Safari-Tabs ({}):", res.total_tabs);
                    for t in &res.tabs {
                        println!(
                            "  [W{}:T{}] {} — {}",
                            t.window_index, t.tab_index, t.title, t.url
                        );
                    }
                }
                _ => emit_json(cli.format, &res)?,
            }
            Ok(())
        }
        SafariAction::Export { output, query } => {
            let res = adapter.tabs(query.as_deref())?;
            if let Some(parent) = output.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent)?;
            }
            let mut md = format!(
                "---\ntype: \"safari.tabs\"\ncount: {}\n---\n\n# Safari Tabs\n\n",
                res.total_tabs
            );
            for t in &res.tabs {
                md.push_str(&format!("- [{}]({})\n", t.title, t.url));
            }
            fs::write(output, md)?;
            match cli.format {
                OutputFormat::Pretty => println!(
                    "{} Safari-Tab(s) als Markdown exportiert nach: {}",
                    res.total_tabs,
                    output.display()
                ),
                _ => emit_json(
                    cli.format,
                    &serde_json::json!({
                        "ok": true,
                        "output": output.display().to_string(),
                        "exported_count": res.total_tabs,
                    }),
                )?,
            }
            Ok(())
        }
        SafariAction::ToNote {
            folder,
            title,
            query,
        } => {
            let res = adapter.tabs(query.as_deref())?;
            if res.tabs.is_empty() {
                return Err(MacflyError::PlanError(
                    "Keine passenden offenen Safari-Tabs gefunden".to_string(),
                ));
            }
            let note_title = title
                .clone()
                .unwrap_or_else(|| format!("Safari Tabs ({} Links)", res.total_tabs));
            let body: String = res
                .tabs
                .iter()
                .map(|t| format!("• {} — {}", t.title, t.url))
                .collect::<Vec<_>>()
                .join("\n");

            let store = PlanStore::default_store();
            let proposal = PlanProposal {
                schema_version: "1.0".to_string(),
                summary: Some(format!(
                    "Safari-Tabs ({}) als Notiz nach '{}' sichern",
                    res.total_tabs, folder
                )),
                operations: vec![PlanOperation::NotesCreate {
                    account: None,
                    folder: folder.clone(),
                    title: note_title,
                    body,
                }],
            };
            let plan = store.create(profile_name, profile, proposal, 900)?;
            emit_plan(cli, profile, &plan)?;
            Ok(())
        }
    }
}

#[cfg(test)]
mod run_summary_tests {
    use super::*;

    #[test]
    fn summary_and_notification_carry_counts_and_folders_only() {
        let s = RunSummary {
            plan_id: "plan-1-abc".to_string(),
            applied: true,
            moved: vec![("Newsletter".to_string(), 8), ("Archiv".to_string(), 4)],
            waiting: 0,
            protected: 3,
            skipped: 1,
        };
        assert_eq!(s.moved_total(), 12);
        let body = s.notification_body();
        assert!(body.contains("12 Mail(s) verschoben: Newsletter 8, Archiv 4"));
        assert!(body.contains("3 geschützt"));
        assert!(s.text().contains("mail rules undo --plan plan-1-abc"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alert_argument_reads_offsets_and_fixed_times() {
        assert_eq!(parse_alert("2w").unwrap().minutes_before, Some(20_160));
        assert_eq!(parse_alert("30m").unwrap().minutes_before, Some(30));
        assert_eq!(
            parse_alert("2027-02-15T09:00").unwrap().at.as_deref(),
            Some("2027-02-15T09:00")
        );
        for bad in ["", "w", "2", "-1d", "2027-02-15", "99999999999w", "1ü"] {
            assert!(parse_alert(bad).is_err(), "{bad}");
        }
    }
}
