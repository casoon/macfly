use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::calendar::{EventChange, EventRemoval, NewEvent, NewReminder, is_local_iso};
use crate::config::{DlpConfig, Preset, ProfileConfig, data_dir};
use crate::dlp::redact;
use crate::error::MacflyError;
use crate::model::compute_sha256_hex;
use crate::plan_text::{Lang, one_line};

/// Eingabeformat, mit dem ein Mensch oder KI-Agent einen Änderungsplan vorschlägt.
///
/// Unbekannte Felder sind überall ein Fehler: Ein Tippfehler (`due_date` statt `due`) ginge sonst
/// still verloren, und der freigegebene Plan täte etwas anderes als gemeint.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanProposal {
    #[serde(default = "default_schema_version")]
    pub schema_version: String,
    #[serde(default)]
    pub summary: Option<String>,
    pub operations: Vec<PlanOperation>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum PlanOperation {
    NotesCreate {
        account: Option<String>,
        folder: String,
        title: String,
        body: String,
    },
    NotesAppend {
        note_id: String,
        #[serde(default)]
        expected_revision: Option<String>,
        text: String,
    },
    NotesMove {
        note_id: String,
        #[serde(default)]
        expected_revision: Option<String>,
        destination_folder: String,
        #[serde(default)]
        destination_account: Option<String>,
    },
    NotesMoveFolderContents {
        source_folder_id: String,
        source_folder_path: String,
        destination_folder_path: String,
        #[serde(default)]
        destination_account: Option<String>,
    },
    NotesCreateFolder {
        account: Option<String>,
        name: String,
        #[serde(default)]
        parent_folder: Option<String>,
    },
    NotesDeleteEmptyFolder {
        folder_id: String,
        folder_name: String,
    },
    MailCreateDraft {
        #[serde(default)]
        account: Option<String>,
        to: Vec<String>,
        #[serde(default)]
        cc: Vec<String>,
        subject: String,
        body: String,
        /// Optional: Name einer Signatur in Apple Mail (sonst aus config.json).
        #[serde(default)]
        signature_name: Option<String>,
        /// Optional: Bezugs-Mail-ID (für Antwort-Kontext im Entwurf).
        #[serde(default)]
        reply_to_local_id: Option<String>,
    },
    MailMarkRead {
        local_id: String,
        /// Betreff der Mail als Gegenprobe (Pflicht); stimmt er nicht, passiert nichts.
        #[serde(default)]
        expected_subject: String,
        account: String,
        mailbox: String,
        read: bool,
    },
    MailMove {
        local_id: String,
        /// Betreff der Mail als Gegenprobe (Pflicht); stimmt er nicht, passiert nichts.
        #[serde(default)]
        expected_subject: String,
        account: String,
        from_mailbox: String,
        to_mailbox: String,
    },
    /// Setzt oder entfernt die Markierung (Flagge) mehrerer Mails.
    MailFlag {
        account: String,
        mailbox: String,
        messages: Vec<MailRef>,
        flagged: bool,
    },
    /// Legt ein neues Postfach (Ordner) im Konto an; ein vorhandenes bleibt unberührt.
    MailCreateMailbox {
        account: String,
        name: String,
    },
    /// Verschiebt mehrere Mails eines Postfachs in ein anderes (eine Operation statt vieler).
    MailMoveBatch {
        account: String,
        from_mailbox: String,
        to_mailbox: String,
        messages: Vec<MailRef>,
    },
    /// Speichert Anhänge ausgewählter Mails als neue Dateien (nie überschreibend).
    MailSaveAttachments {
        account: String,
        mailbox: String,
        messages: Vec<MailRef>,
        destination: String,
        /// Nur diese Endungen (ohne Punkt, z. B. `pdf`); leer: alle.
        #[serde(default)]
        ext: Vec<String>,
    },
    ShortcutsRun {
        name: String,
        #[serde(default)]
        input: Option<String>,
    },
    /// Schließt Erinnerungen ab (oder öffnet sie wieder).
    RemindersComplete {
        reminders: Vec<ReminderRef>,
        #[serde(default = "default_true")]
        completed: bool,
    },
    /// Setzt ein neues Fälligkeitsdatum (ISO, z. B. `2026-12-24T09:00`).
    RemindersReschedule {
        reminders: Vec<ReminderRef>,
        due: String,
    },
    /// Verschiebt Erinnerungen in eine andere Liste.
    RemindersMove {
        reminders: Vec<ReminderRef>,
        to_list: String,
    },
    /// Legt einen Kalendereintrag an. Keine Teilnehmer, es werden keine Einladungen verschickt.
    CalendarCreateEvent(NewEvent),
    /// Ändert Zeit, Text oder Hinweise eines Termins ohne Teilnehmer.
    CalendarUpdateEvent(EventChange),
    /// Löscht einen Termin ohne Teilnehmer; Kalender hat keinen Papierkorb.
    CalendarDeleteEvent(EventRemoval),
    /// Importiert Bilddateien eines Ordners in Apple Fotos (optional in ein Album).
    PhotosImport {
        source_dir: String,
        #[serde(default)]
        album: Option<String>,
        #[serde(default)]
        recursive: bool,
    },
    RemindersCreate(NewReminder),
    /// Legt eine Playlist in Apple Music an (falls nötig) und fügt Titel aus der Mediathek hinzu.
    MusicPlaylistAdd {
        playlist: String,
        /// Persistente Track-IDs aus `macfly music tracks`.
        track_ids: Vec<String>,
        /// Nur mit `true` darf eine schon vorhandene Playlist erweitert werden;
        /// sonst bricht die Operation ab, bevor etwas geschrieben wird.
        #[serde(default)]
        allow_existing: bool,
    },
    /// Verschiebt Dateien oder Ordner in den Papierkorb (Finder, mit „Zurücklegen“); nichts wird gelöscht.
    FilesTrash {
        paths: Vec<String>,
        /// Nur für die Vorschau, z. B. „Downloads älter als 90 Tage“.
        #[serde(default)]
        label: Option<String>,
    },
    /// Exportiert Fotos/Videos aus Apple Photos als neue Dateien (nie überschreibend).
    PhotosExport {
        media_ids: Vec<String>,
        destination: String,
        /// `true`: Originaldateien; `false`: gerenderte JPEGs mit Bearbeitungen.
        #[serde(default)]
        originals: bool,
        #[serde(default)]
        sidecar: SidecarFormat,
        #[serde(default)]
        convert: Option<PhotoConvert>,
        /// Nur für die Vorschau, z. B. der Albumname.
        #[serde(default)]
        label: Option<String>,
    },
}

/// Verweis auf eine Mail. Der Betreff dient als Gegenprobe: Die lokale ID allein kann eine fremde
/// Mail treffen (z. B. bei einer erfundenen oder veralteten ID), der Betreff muss zur Mail passen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MailRef {
    pub local_id: String,
    pub subject: String,
}

/// Verweis auf eine Erinnerung; der Titel dient als Gegenprobe, falls sich die ID geändert hat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReminderRef {
    pub id: String,
    pub title: String,
}

/// Die Betreff-Gegenprobe ist Pflicht: ohne sie träfe eine falsche ID unbemerkt eine fremde Mail.
fn require_subject(subject: &str) -> Result<(), MacflyError> {
    if subject.trim().is_empty() {
        return Err(MacflyError::PlanError(
            "Mail-Operation benötigt den Betreff der Mail als Gegenprobe (`expected_subject` bzw. `subject`); er steht in `mail list`, `mail search` und `mail audit`"
                .to_string(),
        ));
    }
    Ok(())
}

fn default_true() -> bool {
    true
}

/// Die ersten 20 Einträge als Vorschauzeilen; was fehlt, steht als Anzahl darunter.
fn first_lines<T>(items: &[T], text: impl Fn(&T) -> String) -> Vec<String> {
    let mut lines: Vec<String> = items
        .iter()
        .take(20)
        .map(|i| format!("    → {}", text(i)))
        .collect();
    if items.len() > 20 {
        lines.push(format!("    … und {} weitere", items.len() - 20));
    }
    lines
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidecarFormat {
    #[default]
    None,
    Xmp,
    Json,
    Both,
}

impl SidecarFormat {
    pub fn xmp(self) -> bool {
        matches!(self, Self::Xmp | Self::Both)
    }

    pub fn json(self) -> bool {
        matches!(self, Self::Json | Self::Both)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageFormat {
    Jpeg,
    Png,
    Tiff,
    Heic,
}

impl ImageFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::Tiff => "tiff",
            Self::Heic => "heic",
        }
    }

    /// Wert für `sips -s format`.
    pub fn sips_name(self) -> &'static str {
        match self {
            Self::Jpeg => "jpeg",
            Self::Png => "png",
            Self::Tiff => "tiff",
            Self::Heic => "heic",
        }
    }
}

/// Umwandlung der exportierten Bildkopien mit dem macOS-Bordmittel `sips`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoConvert {
    pub format: ImageFormat,
    /// Längste Kante in Pixeln (nur verkleinern).
    #[serde(default)]
    pub max_size: Option<u32>,
    /// 1–100, nur für JPEG und HEIC.
    #[serde(default)]
    pub quality: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reversibility {
    Reversible,
    BestEffort,
    Irreversible,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanStatus {
    PendingApproval,
    Approved,
    PartiallyApplied,
    Applied,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OperationRecord {
    pub index: usize,
    pub succeeded: bool,
    pub message: String,
    pub executed_at_unix: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredPlan {
    pub schema_version: String,
    pub plan_id: String,
    pub profile: String,
    pub summary: String,
    pub created_at_unix: u64,
    pub expires_at_unix: u64,
    pub status: PlanStatus,
    pub risk_level: RiskLevel,
    pub reversibility: Reversibility,
    pub plan_hash: String,
    /// Zufälliger Prüfcode für die menschliche Freigabe. Wird nie an Agenten ausgegeben (siehe `for_output`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub approval_code: String,
    #[serde(default)]
    pub approved_at_unix: Option<u64>,
    /// Wer freigegeben hat: `human` oder `preset:<name>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_by: Option<String>,
    #[serde(default)]
    pub applied_at_unix: Option<u64>,
    pub operations: Vec<PlanOperation>,
    pub preview_lines: Vec<String>,
    /// Auffälligkeiten beim Erstellen, z. B. ein gleicher Termin im Kalender.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default)]
    pub completed_ops: Vec<OperationRecord>,
    /// Je Operation die IDs der Mails, die ein abgebrochener Stapel schon verschoben hat.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub moved_mails: BTreeMap<usize, Vec<String>>,
    /// Je Operation die IDs der Mails eines Blocks, dessen Ausgang unbekannt ist (abgewürgt, Timeout).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub unclear_mails: BTreeMap<usize, Vec<String>>,
}

impl StoredPlan {
    /// Ob schon etwas ausgeführt wurde, auch wenn der Lauf abgewürgt wurde und der Status noch
    /// `Approved` ist.
    pub fn has_started(&self) -> bool {
        self.completed_ops.iter().any(|r| r.succeeded)
            || !self.moved_mails.is_empty()
            || !self.unclear_mails.is_empty()
    }

    /// Kopie für Ausgaben an Terminal, JSON oder MCP — ohne Prüfcode und mit geschwärzten Betreffen
    /// (Pläne aus Mail-Regeln enthalten die echten).
    pub fn for_output(&self, dlp: &DlpConfig) -> Self {
        let mut out = self.clone();
        out.approval_code = String::new();
        for op in &mut out.operations {
            match op {
                PlanOperation::MailMoveBatch { messages, .. }
                | PlanOperation::MailFlag { messages, .. }
                | PlanOperation::MailSaveAttachments { messages, .. } => {
                    for m in messages {
                        m.subject = redact(&m.subject, dlp);
                    }
                }
                PlanOperation::MailMarkRead {
                    expected_subject, ..
                }
                | PlanOperation::MailMove {
                    expected_subject, ..
                } => *expected_subject = redact(expected_subject, dlp),
                _ => {}
            }
        }
        for line in &mut out.preview_lines {
            *line = redact(line, dlp);
        }
        out
    }
}

/// Aktionen mit ihrer Risikostufe — Grundlage für `macfly policy` und die Voreinstellungen.
pub const ACTION_RISKS: &[(&str, RiskLevel)] = &[
    ("notes_create", RiskLevel::Low),
    ("notes_create_folder", RiskLevel::Low),
    ("mail_create_draft", RiskLevel::Low),
    ("mail_mark_read", RiskLevel::Low),
    ("reminders_create", RiskLevel::Low),
    ("music_playlist_add", RiskLevel::Low),
    ("mail_flag", RiskLevel::Low),
    ("mail_create_mailbox", RiskLevel::Low),
    ("reminders_complete", RiskLevel::Low),
    ("reminders_reschedule", RiskLevel::Low),
    ("calendar_create_event", RiskLevel::Low),
    ("reminders_move", RiskLevel::Medium),
    ("calendar_update_event", RiskLevel::Medium),
    ("mail_move_batch", RiskLevel::Medium),
    ("mail_save_attachments", RiskLevel::Medium),
    ("photos_export", RiskLevel::Medium),
    ("notes_append", RiskLevel::Medium),
    ("notes_move", RiskLevel::Medium),
    ("notes_move_folder_contents", RiskLevel::Medium),
    ("notes_delete_empty_folder", RiskLevel::Medium),
    ("mail_move", RiskLevel::Medium),
    ("files_trash", RiskLevel::High),
    ("calendar_delete_event", RiskLevel::High),
    ("photos_import", RiskLevel::High),
    ("shortcuts_run", RiskLevel::High),
];

/// Ob eine einzelne Aktion dieser Risikostufe unter der Voreinstellung automatisch laufen darf.
pub fn preset_allows(preset: Preset, risk: RiskLevel) -> bool {
    match preset {
        Preset::Strict => false,
        Preset::Balanced => risk == RiskLevel::Low,
        Preset::Open => risk <= RiskLevel::Medium,
    }
}

/// Ob ein ganzer Plan unter der Voreinstellung ohne menschliche Freigabe laufen darf.
/// `balanced` nutzt das Plan-Risiko (mehr als 5 Operationen gelten als hoch),
/// `open` prüft nur die einzelnen Operationen.
pub fn preset_auto_approves(preset: Preset, plan_risk: RiskLevel, ops: &[PlanOperation]) -> bool {
    match preset {
        Preset::Strict => false,
        Preset::Balanced => preset_allows(preset, plan_risk),
        Preset::Open => ops.iter().all(|o| preset_allows(preset, o.risk_level())),
    }
}

/// Exklusiver Dateilock gegen parallele oder doppelte Ausführung desselben Plans.
pub struct PlanLock {
    lock_path: PathBuf,
}

impl Drop for PlanLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.lock_path);
    }
}

impl PlanOperation {
    pub fn risk_level(&self) -> RiskLevel {
        match self {
            Self::NotesCreate { .. }
            | Self::NotesCreateFolder { .. }
            | Self::MailCreateDraft { .. }
            | Self::MailMarkRead { .. }
            | Self::RemindersCreate(_)
            | Self::MusicPlaylistAdd { .. }
            | Self::MailFlag { .. }
            | Self::MailCreateMailbox { .. }
            | Self::RemindersComplete { .. }
            | Self::RemindersReschedule { .. }
            | Self::CalendarCreateEvent(_) => RiskLevel::Low,
            Self::NotesAppend { .. }
            | Self::NotesMove { .. }
            | Self::NotesMoveFolderContents { .. }
            | Self::NotesDeleteEmptyFolder { .. }
            | Self::MailMove { .. }
            | Self::MailMoveBatch { .. }
            | Self::RemindersMove { .. }
            // Überschreibt den bisherigen Stand des Termins.
            | Self::CalendarUpdateEvent(_)
            // Schreibt Anhänge als neue Dateien.
            | Self::MailSaveAttachments { .. }
            // Schreibt private Fotos als Dateien auf die Platte, auch wenn nichts überschrieben wird.
            | Self::PhotosExport { .. } => RiskLevel::Medium,
            // Kurzbefehle können beliebige Nebenwirkungen in macOS/externen Diensten auslösen.
            Self::ShortcutsRun { .. } => RiskLevel::High,
            // Entfernt Nutzerdateien vom Ort, auch wenn der Papierkorb sie zurückgibt.
            Self::FilesTrash { .. } => RiskLevel::High,
            // Kalender hat keinen Papierkorb.
            Self::CalendarDeleteEvent(_) => RiskLevel::High,
            // Legt Bilder dauerhaft in der Mediathek an; rückgängig nur über „Zuletzt gelöscht“.
            Self::PhotosImport { .. } => RiskLevel::High,
        }
    }

    pub fn reversibility(&self) -> Reversibility {
        match self {
            Self::ShortcutsRun { .. } | Self::CalendarDeleteEvent(_) => Reversibility::Irreversible,
            Self::NotesAppend { .. }
            | Self::FilesTrash { .. }
            | Self::PhotosImport { .. }
            | Self::CalendarUpdateEvent(_) => Reversibility::BestEffort,
            _ => Reversibility::Reversible,
        }
    }

    /// Vollständige Inhalts- und Diff-Vorschau für die menschliche Prüfung vor Freigabe.
    pub fn detailed_preview(&self) -> Vec<String> {
        let mut lines = vec![format!(
            "{}  [risk: {:?} | reversibility: {:?}]",
            self.preview(),
            self.risk_level(),
            self.reversibility()
        )];
        match self {
            Self::MailCreateDraft {
                account,
                to,
                cc,
                subject,
                body,
                signature_name,
                reply_to_local_id,
            } => {
                if let Some(acc) = account {
                    lines.push(format!("    Account:   {acc}"));
                }
                lines.push(format!("    To:        {}", to.join(", ")));
                if !cc.is_empty() {
                    lines.push(format!("    Cc:        {}", cc.join(", ")));
                }
                lines.push(format!("    Subject:   {subject}"));
                if let Some(sig) = signature_name {
                    lines.push(format!("    Signature: {sig}"));
                }
                if let Some(reply_id) = reply_to_local_id {
                    lines.push(format!("    Reply-To:  {reply_id}"));
                }
                lines.push("    --- Draft body (will NOT be sent automatically) ---".to_string());
                for body_line in body.lines() {
                    lines.push(format!("    | {body_line}"));
                }
                if body.is_empty() {
                    lines.push("    | (leer)".to_string());
                }
            }
            Self::NotesCreate {
                account,
                folder,
                title,
                body,
            } => {
                if let Some(acc) = account {
                    lines.push(format!("    Account: {acc}"));
                }
                lines.push(format!("    Folder:  {folder}"));
                lines.push(format!("    Title:   {title}"));
                lines.push("    --- New note content ---".to_string());
                for body_line in body.lines() {
                    lines.push(format!("    + {body_line}"));
                }
            }
            Self::NotesAppend {
                note_id,
                expected_revision,
                text,
            } => {
                lines.push(format!("    Note ID:  {note_id}"));
                if let Some(rev) = expected_revision {
                    lines.push(format!("    Revision: {rev}"));
                }
                lines.push("    --- Appended text ---".to_string());
                for tline in text.lines() {
                    lines.push(format!("    + {tline}"));
                }
            }
            Self::ShortcutsRun { name, input } => {
                lines.push(format!("    Shortcut: {name}"));
                if let Some(inp) = input {
                    lines.push(format!("    Input:    {inp}"));
                }
                lines.push(
                    "    ! HIGH RISK: Shortcuts can trigger arbitrary macOS or external actions and cannot be rolled back."
                        .to_string(),
                );
            }
            Self::RemindersCreate(r) => {
                if let Some(l) = &r.list {
                    lines.push(format!("    List:  {l}"));
                }
                lines.push(format!("    Title: {}", r.title));
                if let Some(n) = &r.notes {
                    for nline in n.lines() {
                        lines.push(format!("    + {nline}"));
                    }
                }
            }
            Self::MusicPlaylistAdd {
                playlist,
                track_ids,
                allow_existing,
            } => {
                lines.push(format!("    Playlist: {playlist}"));
                lines.push(format!("    Titel:    {}", track_ids.len()));
                if *allow_existing {
                    lines.push("    Vorhandene Playlist wird erweitert".to_string());
                }
            }
            Self::MailFlag { messages, .. } | Self::MailMoveBatch { messages, .. } => {
                lines.push(format!("    Mails:       {}", messages.len()));
                lines.extend(first_lines(messages, |m| {
                    format!("{} · {}", m.local_id, m.subject)
                }));
            }
            Self::MailSaveAttachments {
                messages,
                destination,
                ext,
                ..
            } => {
                lines.push(format!("    Mails:       {}", messages.len()));
                lines.extend(first_lines(messages, |m| {
                    format!("{} · {}", m.local_id, m.subject)
                }));
                lines.push(format!("    Ziel:        {destination}"));
                if !ext.is_empty() {
                    lines.push(format!("    Nur:         {}", ext.join(", ")));
                }
            }
            Self::RemindersComplete { reminders, .. }
            | Self::RemindersReschedule { reminders, .. }
            | Self::RemindersMove { reminders, .. } => {
                lines.extend(first_lines(reminders, |r| r.title.clone()));
            }
            Self::CalendarCreateEvent(e) => {
                lines.extend(e.lines(Lang::De).iter().map(|l| format!("    {l}")));
            }
            Self::CalendarUpdateEvent(e) => {
                lines.extend(e.lines(Lang::De).iter().map(|l| format!("    {l}")));
            }
            Self::CalendarDeleteEvent(e) => {
                lines.extend(e.lines(Lang::De).iter().map(|l| format!("    {l}")));
            }
            Self::PhotosImport {
                source_dir,
                album,
                recursive,
            } => {
                lines.push(format!("    Quelle:      {source_dir}"));
                if let Some(a) = album {
                    lines.push(format!("    Album:       {a}"));
                }
                lines.push(format!(
                    "    Unterordner: {}",
                    if *recursive { "ja" } else { "nein" }
                ));
            }
            Self::FilesTrash { paths, label } => {
                if let Some(l) = label {
                    lines.push(format!("    Quelle:      {l}"));
                }
                lines.push(format!("    Anzahl:      {}", paths.len()));
                for path in paths {
                    lines.push(format!("    → Papierkorb: {path}"));
                }
            }
            Self::PhotosExport {
                media_ids,
                destination,
                originals,
                sidecar,
                convert,
                label,
            } => {
                if let Some(l) = label {
                    lines.push(format!("    Quelle:      {l}"));
                }
                lines.push(format!("    Anzahl:      {}", media_ids.len()));
                lines.push(format!("    Ziel:        {destination}"));
                lines.push(format!(
                    "    Fassung:     {}",
                    if *originals {
                        "Originaldateien"
                    } else {
                        "gerenderte JPEGs (mit Bearbeitungen)"
                    }
                ));
                lines.push(format!("    Metadaten:   {sidecar:?}"));
                if let Some(c) = convert {
                    let mut conv = format!("    Umwandlung:  {:?}", c.format);
                    if let Some(m) = c.max_size {
                        conv.push_str(&format!(", max. {m} px"));
                    }
                    if let Some(q) = c.quality {
                        conv.push_str(&format!(", Qualität {q}"));
                    }
                    lines.push(conv);
                }
                lines.push(
                    "    Bestehende Dateien werden nie überschrieben; Fotos in Apple Photos bleiben unverändert."
                        .to_string(),
                );
            }
            _ => {}
        }
        lines.iter().map(|l| one_line(l)).collect()
    }

    pub fn preview(&self) -> String {
        one_line(&self.preview_text())
    }

    fn preview_text(&self) -> String {
        match self {
            Self::NotesCreate {
                folder,
                title,
                body,
                ..
            } => format!(
                "[notes.create] Neue Notiz '{}' in Ordner '{}' ({} Zeichen)",
                title,
                folder,
                body.chars().count()
            ),
            Self::NotesAppend { note_id, text, .. } => format!(
                "[notes.append] An Notiz '{}' anhängen ({} Zeichen)",
                note_id,
                text.chars().count()
            ),
            Self::NotesMove {
                note_id,
                destination_folder,
                ..
            } => format!(
                "[notes.move] Notiz '{}' → Ordner '{}'",
                note_id, destination_folder
            ),
            Self::NotesMoveFolderContents {
                source_folder_path,
                destination_folder_path,
                ..
            } => format!(
                "[notes.move_folder_contents] Alle Notizen aus '{}' → '{}'",
                source_folder_path, destination_folder_path
            ),
            Self::NotesCreateFolder {
                name,
                parent_folder,
                ..
            } => match parent_folder {
                Some(p) => format!("[notes.create_folder] Neuer Unterordner '{p}/{name}'"),
                None => format!("[notes.create_folder] Neuer Ordner '{name}'"),
            },
            Self::NotesDeleteEmptyFolder {
                folder_id,
                folder_name,
            } => format!(
                "[notes.delete_empty_folder] Leeren Ordner '{}' ({}) entfernen",
                folder_name, folder_id
            ),
            Self::MailCreateDraft {
                to, subject, body, ..
            } => format!(
                "[mail.create_draft] Entwurf an {} | Betreff: '{}' ({} Zeichen, KEIN Versand)",
                to.join(", "),
                subject,
                body.chars().count()
            ),
            Self::MailMarkRead {
                local_id,
                mailbox,
                read,
                ..
            } => format!(
                "[mail.mark_read] Mail '{}' in '{}' als {} markieren",
                local_id,
                mailbox,
                if *read { "gelesen" } else { "ungelesen" }
            ),
            Self::MailMove {
                local_id,
                from_mailbox,
                to_mailbox,
                ..
            } => format!(
                "[mail.move] Mail '{}' von '{}' → '{}'",
                local_id, from_mailbox, to_mailbox
            ),
            Self::ShortcutsRun { name, input } => match input {
                Some(_) => format!("[shortcuts.run] Kurzbefehl '{name}' (mit Eingabe) ausführen"),
                None => format!("[shortcuts.run] Kurzbefehl '{name}' ausführen"),
            },
            Self::RemindersCreate(r) => format!(
                "[reminders.create] Neue Erinnerung '{}'{}{}",
                r.title,
                r.list
                    .as_ref()
                    .map(|l| format!(" in Liste '{l}'"))
                    .unwrap_or_default(),
                r.extras(Lang::De)
            ),
            Self::MusicPlaylistAdd {
                playlist,
                track_ids,
                allow_existing,
            } => format!(
                "[music.playlist_add] {} Titel → Playlist '{playlist}'{}",
                track_ids.len(),
                if *allow_existing {
                    " (darf vorhandene erweitern)"
                } else {
                    " (nur neu; vorhandene Playlist wird abgelehnt)"
                }
            ),
            Self::MailCreateMailbox { account, name } => {
                format!("[mail.create_mailbox] Neues Postfach '{name}' in '{account}'")
            }
            Self::MailFlag {
                messages, flagged, ..
            } => format!(
                "[mail.flag] {} Mail(s) {}",
                messages.len(),
                if *flagged {
                    "markieren"
                } else {
                    "Markierung entfernen"
                }
            ),
            Self::MailMoveBatch {
                messages,
                from_mailbox,
                to_mailbox,
                ..
            } => format!(
                "[mail.move_batch] {} Mail(s) von '{from_mailbox}' → '{to_mailbox}'",
                messages.len()
            ),
            Self::MailSaveAttachments {
                messages,
                destination,
                ..
            } => format!(
                "[mail.save_attachments] Anhänge von {} Mail(s) → '{destination}'",
                messages.len()
            ),
            Self::RemindersComplete {
                reminders,
                completed,
            } => format!(
                "[reminders.complete] {} Erinnerung(en) {}",
                reminders.len(),
                if *completed {
                    "abschließen"
                } else {
                    "wieder öffnen"
                }
            ),
            Self::RemindersReschedule { reminders, due } => format!(
                "[reminders.reschedule] {} Erinnerung(en) auf {due}",
                reminders.len()
            ),
            Self::RemindersMove { reminders, to_list } => format!(
                "[reminders.move] {} Erinnerung(en) → Liste '{to_list}'",
                reminders.len()
            ),
            Self::CalendarCreateEvent(e) => format!(
                "[calendar.create_event] '{}' {}{}",
                e.title,
                e.time_text(),
                e.extras(Lang::De)
            ),
            Self::CalendarUpdateEvent(e) => format!(
                "[calendar.update_event] '{}': {}",
                e.title,
                e.lines(Lang::De).join(" · ")
            ),
            Self::CalendarDeleteEvent(e) => format!(
                "[calendar.delete_event] '{}' endgültig löschen (Kalender '{}'{})",
                e.title,
                e.calendar,
                if e.whole_series { ", ganze Serie" } else { "" }
            ),
            Self::PhotosImport {
                source_dir, album, ..
            } => format!(
                "[photos.import] Ordner '{source_dir}' → Fotos{}",
                album
                    .as_ref()
                    .map(|a| format!(" (Album '{a}')"))
                    .unwrap_or_default()
            ),
            Self::FilesTrash { paths, .. } => {
                format!("[files.trash] {} Objekt(e) → Papierkorb", paths.len())
            }
            Self::PhotosExport {
                media_ids,
                destination,
                originals,
                ..
            } => format!(
                "[photos.export] {} {} → '{}'",
                media_ids.len(),
                if *originals {
                    "Original(e)"
                } else {
                    "gerenderte(s) Foto(s)"
                },
                destination
            ),
        }
    }

    pub fn validate_against_profile(
        &self,
        profile_name: &str,
        profile: &ProfileConfig,
    ) -> Result<(), MacflyError> {
        match self {
            Self::NotesCreate {
                account, folder, ..
            } => {
                if let Some(acc) = account
                    && !profile.notes.is_account_allowed(acc)
                {
                    return Err(MacflyError::ScopeDenied(format!(
                        "Notes-Account '{acc}' im Profil '{profile_name}' nicht erlaubt"
                    )));
                }
                if !profile.notes.is_folder_allowed(folder) {
                    return Err(MacflyError::ScopeDenied(format!(
                        "Zielordner '{folder}' im Profil '{profile_name}' gesperrt"
                    )));
                }
            }
            Self::NotesMove {
                destination_folder,
                destination_account,
                ..
            } => {
                if let Some(acc) = destination_account
                    && !profile.notes.is_account_allowed(acc)
                {
                    return Err(MacflyError::ScopeDenied(format!(
                        "Ziel-Account '{acc}' im Profil '{profile_name}' nicht erlaubt"
                    )));
                }
                if !profile.notes.is_folder_allowed(destination_folder) {
                    return Err(MacflyError::ScopeDenied(format!(
                        "Zielordner '{destination_folder}' im Profil '{profile_name}' gesperrt"
                    )));
                }
            }
            Self::NotesMoveFolderContents {
                source_folder_path,
                destination_folder_path,
                destination_account,
                ..
            } => {
                if let Some(acc) = destination_account
                    && !profile.notes.is_account_allowed(acc)
                {
                    return Err(MacflyError::ScopeDenied(format!(
                        "Ziel-Account '{acc}' im Profil '{profile_name}' nicht erlaubt"
                    )));
                }
                if !profile.notes.is_folder_allowed(source_folder_path)
                    || !profile.notes.is_folder_allowed(destination_folder_path)
                {
                    return Err(MacflyError::ScopeDenied(format!(
                        "Verschiebung '{source_folder_path}' → '{destination_folder_path}' im Profil '{profile_name}' gesperrt"
                    )));
                }
            }
            Self::NotesCreateFolder {
                account,
                name,
                parent_folder,
            } => {
                if let Some(acc) = account
                    && !profile.notes.is_account_allowed(acc)
                {
                    return Err(MacflyError::ScopeDenied(format!(
                        "Notes-Account '{acc}' im Profil '{profile_name}' nicht erlaubt"
                    )));
                }
                let path = match parent_folder {
                    Some(parent) => format!("{parent}/{name}"),
                    None => name.clone(),
                };
                if !profile.notes.is_folder_allowed(&path) {
                    return Err(MacflyError::ScopeDenied(format!(
                        "Ordner '{path}' im Profil '{profile_name}' gesperrt"
                    )));
                }
            }
            Self::NotesDeleteEmptyFolder { folder_name, .. } => {
                if !profile.notes.is_folder_allowed(folder_name) {
                    return Err(MacflyError::ScopeDenied(format!(
                        "Ordner '{folder_name}' im Profil '{profile_name}' gesperrt"
                    )));
                }
            }
            // Ordner und Konto der Notiz kennt erst das Skript; es prüft sie vor dem Schreiben.
            Self::NotesAppend { .. } => {}
            Self::MailCreateDraft { account, to, .. } => {
                if to.is_empty() {
                    return Err(MacflyError::PlanError(
                        "mail.create_draft benötigt mindestens einen Empfänger in `to`".to_string(),
                    ));
                }
                if let Some(acc) = account
                    && !profile.mail.is_account_allowed(acc)
                {
                    return Err(MacflyError::ScopeDenied(format!(
                        "Mail-Account '{acc}' im Profil '{profile_name}' nicht erlaubt"
                    )));
                }
            }
            Self::MailMarkRead {
                account,
                mailbox,
                expected_subject,
                ..
            } => {
                require_subject(expected_subject)?;
                if !profile.mail.is_account_allowed(account)
                    || !profile.mail.is_mailbox_allowed(mailbox)
                {
                    return Err(MacflyError::ScopeDenied(format!(
                        "Postfach '{account}/{mailbox}' im Profil '{profile_name}' gesperrt"
                    )));
                }
            }
            Self::MailMove {
                account,
                from_mailbox,
                to_mailbox,
                expected_subject,
                ..
            } => {
                require_subject(expected_subject)?;
                if !profile.mail.is_account_allowed(account)
                    || !profile.mail.is_mailbox_allowed(from_mailbox)
                    || !profile.mail.is_mailbox_allowed(to_mailbox)
                {
                    return Err(MacflyError::ScopeDenied(format!(
                        "Mail-Verschiebung in '{account}' im Profil '{profile_name}' gesperrt"
                    )));
                }
            }
            Self::ShortcutsRun { name, .. } => {
                if !profile.shortcuts.is_allowed(name) {
                    return Err(MacflyError::ScopeDenied(format!(
                        "Kurzbefehl '{name}' ist im Profil '{profile_name}' nicht in `shortcuts.allow` freigegeben"
                    )));
                }
            }
            Self::RemindersCreate(r) => r.validate()?,
            Self::MusicPlaylistAdd {
                playlist,
                track_ids,
                ..
            } => {
                if playlist.trim().is_empty() || track_ids.is_empty() {
                    return Err(MacflyError::PlanError(
                        "music.playlist_add benötigt Playlist-Namen und mindestens eine Track-ID"
                            .to_string(),
                    ));
                }
            }
            Self::MailCreateMailbox { account, name } => {
                if name.trim().is_empty() || name.contains('/') {
                    return Err(MacflyError::PlanError(
                        "mail.create_mailbox benötigt einen Namen ohne '/'".to_string(),
                    ));
                }
                if !profile.mail.is_account_allowed(account) {
                    return Err(MacflyError::ScopeDenied(format!(
                        "Mail-Account '{account}' ist im Profil '{profile_name}' nicht freigegeben"
                    )));
                }
                if !profile.mail.is_mailbox_allowed(name) {
                    return Err(MacflyError::ScopeDenied(format!(
                        "Postfach '{name}' ist im Profil '{profile_name}' gesperrt"
                    )));
                }
            }
            Self::MailFlag {
                account,
                mailbox,
                messages,
                ..
            }
            | Self::MailMoveBatch {
                account,
                from_mailbox: mailbox,
                messages,
                ..
            }
            | Self::MailSaveAttachments {
                account,
                mailbox,
                messages,
                ..
            } => {
                if messages.is_empty() {
                    return Err(MacflyError::PlanError(
                        "Mail-Operation benötigt mindestens eine Mail (ID und Betreff)".to_string(),
                    ));
                }
                for m in messages.iter() {
                    if m.local_id.trim().is_empty() {
                        return Err(MacflyError::PlanError(
                            "Mail-Verweis ohne `local_id`".to_string(),
                        ));
                    }
                    require_subject(&m.subject)?;
                }
                if !profile.mail.is_account_allowed(account) {
                    return Err(MacflyError::ScopeDenied(format!(
                        "Mail-Account '{account}' ist im Profil '{profile_name}' nicht freigegeben"
                    )));
                }
                if !profile.mail.is_mailbox_allowed(mailbox) {
                    return Err(MacflyError::ScopeDenied(format!(
                        "Postfach '{mailbox}' ist im Profil '{profile_name}' gesperrt"
                    )));
                }
                if let Self::MailMoveBatch { to_mailbox, .. } = self
                    && !profile.mail.is_mailbox_allowed(to_mailbox)
                {
                    return Err(MacflyError::ScopeDenied(format!(
                        "Postfach '{to_mailbox}' ist im Profil '{profile_name}' gesperrt"
                    )));
                }
                if let Self::MailSaveAttachments { destination, .. } = self {
                    profile.export.check_destination(destination)?;
                }
            }
            Self::RemindersComplete { reminders, .. }
            | Self::RemindersReschedule { reminders, .. }
            | Self::RemindersMove { reminders, .. } => {
                if reminders.is_empty() || reminders.iter().any(|r| r.id.trim().is_empty()) {
                    return Err(MacflyError::PlanError(
                        "Reminders-Operation benötigt Erinnerungen mit ID".to_string(),
                    ));
                }
                if let Self::RemindersReschedule { due, .. } = self
                    && !is_local_iso(due)
                {
                    return Err(MacflyError::PlanError(
                        "reminders.reschedule: `due` muss `YYYY-MM-DDTHH:MM` sein".to_string(),
                    ));
                }
                if let Self::RemindersMove { to_list, .. } = self
                    && to_list.trim().is_empty()
                {
                    return Err(MacflyError::PlanError(
                        "reminders.move benötigt eine Zielliste".to_string(),
                    ));
                }
            }
            Self::CalendarCreateEvent(e) => e.validate()?,
            Self::CalendarUpdateEvent(e) => e.validate()?,
            Self::CalendarDeleteEvent(e) => e.validate()?,
            Self::PhotosImport { source_dir, .. } => {
                profile.export.check_destination(source_dir)?;
            }
            Self::FilesTrash { paths, .. } => {
                if paths.is_empty() {
                    return Err(MacflyError::PlanError(
                        "files.trash benötigt mindestens einen Pfad".to_string(),
                    ));
                }
                for path in paths {
                    profile.hygiene.check_path(path)?;
                }
            }
            Self::PhotosExport {
                media_ids,
                destination,
                convert,
                ..
            } => {
                if media_ids.is_empty() {
                    return Err(MacflyError::PlanError(
                        "photos.export benötigt mindestens eine Medien-ID".to_string(),
                    ));
                }
                profile.export.check_destination(destination)?;
                if let Some(c) = convert {
                    if c.max_size == Some(0) {
                        return Err(MacflyError::PlanError(
                            "photos.export: `max_size` muss größer als 0 sein".to_string(),
                        ));
                    }
                    if let Some(q) = c.quality
                        && !(1..=100).contains(&q)
                    {
                        return Err(MacflyError::PlanError(
                            "photos.export: `quality` muss zwischen 1 und 100 liegen".to_string(),
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

pub struct PlanStore {
    plans_dir: PathBuf,
}

impl PlanStore {
    pub fn default_store() -> Self {
        Self::new(data_dir().join("plans"))
    }

    pub fn new(plans_dir: PathBuf) -> Self {
        Self { plans_dir }
    }

    pub fn create(
        &self,
        profile_name: &str,
        profile: &ProfileConfig,
        proposal: PlanProposal,
        ttl_secs: u64,
    ) -> Result<StoredPlan, MacflyError> {
        if proposal.operations.is_empty() {
            return Err(MacflyError::PlanError(
                "Änderungsplan enthält keine Operationen".to_string(),
            ));
        }

        for op in &proposal.operations {
            op.validate_against_profile(profile_name, profile)?;
        }

        let now = now_unix();
        let canonical_ops = serde_json::to_string(&proposal.operations)?;
        let hash_input = format!("{profile_name}\n{canonical_ops}");
        let full_hash = compute_sha256_hex(&hash_input);
        let plan_hash = format!("sha256:{full_hash}");
        let approval_code = random_approval_code()?;
        let plan_id = format!("plan-{now}-{}", &full_hash[..8]);

        let mut risk_level = proposal
            .operations
            .iter()
            .map(PlanOperation::risk_level)
            .max()
            .unwrap_or(RiskLevel::Low);
        if proposal.operations.len() > 5 && risk_level < RiskLevel::High {
            risk_level = RiskLevel::High;
        }

        let reversibility = if proposal
            .operations
            .iter()
            .any(|o| o.reversibility() == Reversibility::Irreversible)
        {
            Reversibility::Irreversible
        } else if proposal
            .operations
            .iter()
            .any(|o| o.reversibility() == Reversibility::BestEffort)
        {
            Reversibility::BestEffort
        } else {
            Reversibility::Reversible
        };

        let preview_lines: Vec<String> = proposal
            .operations
            .iter()
            .map(PlanOperation::preview)
            .collect();
        let summary = proposal
            .summary
            .unwrap_or_else(|| format!("{} Operation(en)", proposal.operations.len()));

        let auto_approved = preset_auto_approves(profile.preset, risk_level, &proposal.operations);

        let plan = StoredPlan {
            schema_version: "1.0".to_string(),
            plan_id,
            profile: profile_name.to_string(),
            summary,
            created_at_unix: now,
            expires_at_unix: now + ttl_secs,
            status: if auto_approved {
                PlanStatus::Approved
            } else {
                PlanStatus::PendingApproval
            },
            risk_level,
            reversibility,
            plan_hash,
            approval_code,
            approved_at_unix: auto_approved.then_some(now),
            approved_by: auto_approved.then(|| format!("preset:{}", profile.preset.name())),
            applied_at_unix: None,
            operations: proposal.operations,
            preview_lines,
            warnings: Vec::new(),
            completed_ops: Vec::new(),
            moved_mails: BTreeMap::new(),
            unclear_mails: BTreeMap::new(),
        };

        self.save(&plan)?;
        Ok(plan)
    }

    pub fn load(&self, plan_id: &str) -> Result<StoredPlan, MacflyError> {
        let path = self.plan_path(plan_id)?;
        if !path.exists() {
            return Err(MacflyError::NotFound(format!(
                "Plan '{plan_id}' nicht gefunden"
            )));
        }
        let raw = fs::read_to_string(&path)?;
        let plan: StoredPlan = serde_json::from_str(&raw)?;
        verify_plan_integrity(&plan)?;
        Ok(plan)
    }

    pub fn list(&self) -> Result<Vec<StoredPlan>, MacflyError> {
        if !self.plans_dir.exists() {
            return Ok(Vec::new());
        }
        let mut plans = Vec::new();
        for entry in fs::read_dir(&self.plans_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if let Ok(raw) = fs::read_to_string(&path)
                && let Ok(plan) = serde_json::from_str::<StoredPlan>(&raw)
            {
                plans.push(plan);
            }
        }
        plans.sort_by_key(|a| std::cmp::Reverse(a.created_at_unix));
        Ok(plans)
    }

    pub fn approve(&self, plan_id: &str, confirm_code: &str) -> Result<StoredPlan, MacflyError> {
        self.approve_checked(plan_id, Some(confirm_code), "human")
    }

    /// Freigabe nach erfolgreicher Touch-ID-Abfrage (statt Prüfcode).
    pub fn approve_touch_id(&self, plan_id: &str) -> Result<StoredPlan, MacflyError> {
        self.approve_checked(plan_id, None, "human:touch_id")
    }

    /// Freigabe nach erfolgreicher macOS-Authentifizierung (Touch ID, Watch oder Passwort).
    pub fn approve_system_auth(&self, plan_id: &str) -> Result<StoredPlan, MacflyError> {
        self.approve_checked(plan_id, None, "human:system_auth")
    }

    /// Freigabe durch einen vorher bestätigten Mail-Regelsatz (`macfly mail rules trust`).
    /// Gilt nur für Pläne, die ausschließlich aus `mail_move_batch` bestehen und höchstens
    /// `max_mails` Mails verschieben.
    pub fn approve_trusted_mail_rules(
        &self,
        plan_id: &str,
        rules_hash: &str,
        max_mails: usize,
    ) -> Result<StoredPlan, MacflyError> {
        let plan = self.load(plan_id)?;
        if plan
            .summary
            .starts_with(crate::mail_undo::UNDO_SUMMARY_PREFIX)
        {
            return Err(MacflyError::ApprovalError(
                "Rückgängig-Pläne brauchen immer die normale Freigabe, nie das Vertrauen in Mail-Regeln"
                    .to_string(),
            ));
        }
        let mut total = 0usize;
        for op in &plan.operations {
            match op {
                PlanOperation::MailMoveBatch { messages, .. } => total += messages.len(),
                _ => {
                    return Err(MacflyError::ApprovalError(
                        "Vertrauen in Mail-Regeln gilt nur für `mail_move_batch`".to_string(),
                    ));
                }
            }
        }
        if total > max_mails {
            return Err(MacflyError::ApprovalError(format!(
                "{total} Mails überschreiten die Obergrenze von {max_mails} für automatische Freigabe"
            )));
        }
        let short: String = rules_hash.chars().take(19).collect();
        self.approve_checked(plan_id, None, &format!("trusted:mail-rules:{short}"))
    }

    fn approve_checked(
        &self,
        plan_id: &str,
        confirm_code: Option<&str>,
        approved_by: &str,
    ) -> Result<StoredPlan, MacflyError> {
        let mut plan = self.load(plan_id)?;
        let now = now_unix();
        if now > plan.expires_at_unix {
            return Err(MacflyError::ApprovalError(format!(
                "Plan '{plan_id}' ist abgelaufen (bitte neu erstellen)"
            )));
        }
        if plan.status != PlanStatus::PendingApproval {
            return Err(MacflyError::ApprovalError(format!(
                "Plan '{plan_id}' hat Status {:?} und kann nicht erneut freigegeben werden",
                plan.status
            )));
        }
        if let Some(code) = confirm_code
            && !code.trim().eq_ignore_ascii_case(&plan.approval_code)
        {
            return Err(MacflyError::ApprovalError(
                "Ungültiger Bestätigungscode".to_string(),
            ));
        }
        plan.status = PlanStatus::Approved;
        plan.approved_at_unix = Some(now);
        plan.approved_by = Some(approved_by.to_string());
        self.save(&plan)?;
        Ok(plan)
    }

    pub fn save(&self, plan: &StoredPlan) -> Result<(), MacflyError> {
        ensure_private_dir(&self.plans_dir)?;
        let path = self.plan_path(&plan.plan_id)?;
        let json = serde_json::to_string_pretty(plan)?;
        write_private_file(&path, &format!("{json}\n"))?;
        Ok(())
    }

    pub fn acquire_lock(&self, plan_id: &str) -> Result<PlanLock, MacflyError> {
        ensure_private_dir(&self.plans_dir)?;
        let plan_path = self.plan_path(plan_id)?;
        let lock_path = plan_path.with_extension("lock");
        remove_stale_lock(&lock_path);
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock_path)
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    MacflyError::ApprovalError(format!(
                        "Plan '{plan_id}' wird bereits von einem anderen Prozess ausgeführt (Lock aktiv: {})",
                        lock_path.display()
                    ))
                } else {
                    MacflyError::Io(e)
                }
            })?;
        let _ = writeln!(file, "pid={} started_at={}", std::process::id(), now_unix());
        Ok(PlanLock { lock_path })
    }

    fn plan_path(&self, plan_id: &str) -> Result<PathBuf, MacflyError> {
        if plan_id.contains('/') || plan_id.contains('\\') || plan_id.contains("..") {
            return Err(MacflyError::PlanError(format!(
                "Ungültige Plan-ID '{plan_id}'"
            )));
        }
        Ok(self.plans_dir.join(format!("{plan_id}.json")))
    }
}

/// Räumt einen Lock weg, dessen Prozess nicht mehr läuft (z. B. nach einem Abbruch).
fn remove_stale_lock(lock_path: &Path) {
    let Some(pid) = lock_pid(lock_path) else {
        return;
    };
    // Nur wenn `ps` läuft und den Prozess nicht findet, gilt der Lock als verwaist.
    let gone = Command::new("/bin/ps")
        .args(["-p", &pid.to_string(), "-o", "pid="])
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|o| o.status.code() == Some(1) && o.stdout.is_empty());
    if !gone {
        return;
    }
    // Erst umbenennen, dann prüfen: Hat inzwischen ein anderer Prozess den Lock geholt, bekommt er ihn zurück.
    let aside = lock_path.with_extension(format!("stale-{}", std::process::id()));
    if fs::rename(lock_path, &aside).is_ok() {
        if lock_pid(&aside) != Some(pid) {
            let _ = fs::hard_link(&aside, lock_path);
        }
        let _ = fs::remove_file(&aside);
    }
}

fn lock_pid(path: &Path) -> Option<u32> {
    fs::read_to_string(path)
        .ok()?
        .strip_prefix("pid=")?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

pub fn verify_plan_integrity(plan: &StoredPlan) -> Result<(), MacflyError> {
    let canonical_ops = serde_json::to_string(&plan.operations)?;
    let expected = format!(
        "sha256:{}",
        compute_sha256_hex(&format!("{}\n{}", plan.profile, canonical_ops))
    );
    if plan.plan_hash != expected {
        return Err(MacflyError::ApprovalError(format!(
            "Integritätsfehler: Plan '{}' wurde nach Erstellung verändert!",
            plan.plan_id
        )));
    }
    Ok(())
}

/// 6-stelliger Prüfcode aus `/dev/urandom` — nicht aus dem Plan-Hash ableitbar.
fn random_approval_code() -> Result<String, MacflyError> {
    let mut buf = [0u8; 3];
    fs::File::open("/dev/urandom")?.read_exact(&mut buf)?;
    Ok(buf.iter().map(|b| format!("{b:02X}")).collect())
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn ensure_private_dir(path: &Path) -> Result<(), MacflyError> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

pub fn write_private_file(path: &Path, content: &str) -> Result<(), MacflyError> {
    fs::write(path, content)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn default_schema_version() -> String {
    "1.0".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(tag: &str) -> PlanStore {
        let dir = std::env::temp_dir().join(format!("macfly-test-{tag}-{}", now_unix()));
        let _ = fs::remove_dir_all(&dir);
        PlanStore::new(dir)
    }

    #[test]
    fn plan_create_approve_and_tamper_detection() {
        let store = temp_store("tamper");
        let profile = ProfileConfig::default();
        let proposal = PlanProposal {
            schema_version: "1.0".to_string(),
            summary: Some("Ordner aufräumen".to_string()),
            operations: vec![PlanOperation::NotesMove {
                note_id: "x-coredata://123".to_string(),
                expected_revision: None,
                destination_folder: "Archiv".to_string(),
                destination_account: None,
            }],
        };

        let plan = store.create("default", &profile, proposal, 600).unwrap();
        assert_eq!(plan.status, PlanStatus::PendingApproval);
        assert_eq!(plan.risk_level, RiskLevel::Medium);
        assert_eq!(plan.approval_code.len(), 6);
        assert!(
            !plan
                .plan_hash
                .to_ascii_uppercase()
                .contains(&plan.approval_code)
        );
        assert!(
            !serde_json::to_string(&plan.for_output(&DlpConfig::default()))
                .unwrap()
                .contains("approval_code")
        );

        // Falscher Code wird abgewiesen
        assert!(store.approve(&plan.plan_id, "000000").is_err());

        // Richtiger Code gibt frei
        let wrong = store
            .approve(&plan.plan_id, "000000")
            .unwrap_err()
            .to_string();
        assert!(!wrong.contains(&plan.approval_code));
        let approved = store.approve(&plan.plan_id, &plan.approval_code).unwrap();
        assert_eq!(approved.status, PlanStatus::Approved);
        assert_eq!(approved.approved_by.as_deref(), Some("human"));

        // Manipulation der gespeicherten Datei wird erkannt
        let path = store.plan_path(&plan.plan_id).unwrap();
        let raw = fs::read_to_string(&path)
            .unwrap()
            .replace("Archiv", "Manipuliert");
        fs::write(&path, raw).unwrap();
        assert!(store.load(&plan.plan_id).is_err());
    }

    #[test]
    fn unknown_fields_and_impossible_dates_are_rejected() {
        let parse = |s: &str| serde_json::from_str::<PlanOperation>(s);
        let err = parse(r#"{"action":"reminders_create","title":"x","due_date":"2027-01-01"}"#)
            .unwrap_err()
            .to_string();
        assert!(err.contains("due_date"), "{err}");
        assert!(
            parse(r#"{"action":"notes_move","note_id":"1","destination_folder":"A","folder":"B"}"#)
                .is_err()
        );
        assert!(parse(r#"{"action":"mail_flag","account":"A","mailbox":"B","flagged":true,"messages":[{"local_id":"1","subject":"s","sender":"x"}]}"#).is_err());
        assert!(
            serde_json::from_str::<PlanProposal>(r#"{"operations":[],"profile":"open"}"#).is_err()
        );
        for (date, ok) in [
            ("2027-02-28", true),
            ("2028-02-29", true),
            ("2027-02-29", false),
            ("2027-02-30", false),
            ("2027-13-01", false),
            ("2027-00-10", false),
        ] {
            assert_eq!(crate::calendar::is_local_date(date), ok, "{date}");
        }
        assert!(is_local_iso("2027-01-01T23:59"));
        assert!(!is_local_iso("2027-01-01T24:00"));
        assert!(!is_local_iso("2027-02-30T09:00"));
    }

    #[test]
    fn blocked_folders_stop_plans_at_every_level() {
        let mut profile = ProfileConfig::default();
        profile.notes.deny_folders = vec!["Privat".to_string()];
        let denied = |json: &str| {
            serde_json::from_str::<PlanOperation>(json)
                .unwrap()
                .validate_against_profile("p", &profile)
                .is_err()
        };
        for json in [
            r#"{"action":"notes_create","folder":"Arbeit/Privat","title":"t","body":"b"}"#,
            r#"{"action":"notes_create_folder","name":"Neu","parent_folder":"Privat"}"#,
            r#"{"action":"notes_create_folder","name":"Neu","parent_folder":"Arbeit/Privat"}"#,
            r#"{"action":"notes_move","note_id":"1","destination_folder":"Privat/Alt"}"#,
            r#"{"action":"notes_move_folder_contents","source_folder_id":"1","source_folder_path":"Privat/Alt","destination_folder_path":"X"}"#,
            r#"{"action":"notes_delete_empty_folder","folder_id":"1","folder_name":"Privat/Alt"}"#,
        ] {
            assert!(denied(json), "{json}");
        }
        assert!(!denied(
            r#"{"action":"notes_create_folder","name":"Neu","parent_folder":"Arbeit"}"#
        ));
    }

    #[test]
    fn a_lock_of_a_dead_process_is_taken_over() {
        let store = temp_store("stale-lock");
        let held = store.acquire_lock("plan-1").unwrap();
        assert!(store.acquire_lock("plan-1").is_err());
        drop(held);
        let lock = store.plans_dir.join("plan-1.lock");
        // PIDs auf macOS enden bei 99999.
        fs::write(&lock, "pid=999999 started_at=1\n").unwrap();
        assert!(store.acquire_lock("plan-1").is_ok());
        assert!(!lock.exists());
    }

    #[test]
    fn output_redacts_subjects_but_the_plan_keeps_them() {
        let subject = "Konto DE89 3704 0044 0532 0130 00";
        let plan = temp_store("redact")
            .create(
                "default",
                &ProfileConfig::default(),
                PlanProposal {
                    schema_version: "1.0".to_string(),
                    summary: None,
                    operations: vec![PlanOperation::MailMoveBatch {
                        account: "A".to_string(),
                        from_mailbox: "INBOX".to_string(),
                        to_mailbox: "Archiv".to_string(),
                        messages: vec![MailRef {
                            local_id: "1".to_string(),
                            subject: subject.to_string(),
                        }],
                    }],
                },
                600,
            )
            .unwrap();
        let has_iban = |p: &StoredPlan| serde_json::to_string(p).unwrap().contains("0532");
        assert!(has_iban(&plan));
        assert!(!has_iban(&plan.for_output(&DlpConfig::default())));
    }

    #[test]
    fn preview_lines_stay_on_one_line() {
        let op = PlanOperation::NotesCreate {
            account: None,
            folder: "A".to_string(),
            title: "x\n[notes.move] gefälscht\u{1b}[2J".to_string(),
            body: String::new(),
        };
        assert!(!op.preview().contains(['\n', '\u{1b}']));
        assert!(op.detailed_preview().iter().all(|l| !l.contains('\n')));
    }

    #[test]
    fn trusted_mail_rules_approve_only_small_move_plans() {
        let store = temp_store("trusted");
        let profile = ProfileConfig::default();
        let batch = |n: usize| PlanOperation::MailMoveBatch {
            account: "iCloud".to_string(),
            from_mailbox: "INBOX".to_string(),
            to_mailbox: "Newsletter".to_string(),
            messages: (0..n).map(|i| mref(&i.to_string(), "Betreff")).collect(),
        };
        let make = |ops: Vec<PlanOperation>| {
            store
                .create(
                    "default",
                    &profile,
                    PlanProposal {
                        schema_version: "1.0".to_string(),
                        summary: Some("t".to_string()),
                        operations: ops,
                    },
                    600,
                )
                .unwrap()
        };

        let small = make(vec![batch(3)]);
        let ok = store
            .approve_trusted_mail_rules(&small.plan_id, "sha256:abcdef0123456789abcdef", 5)
            .unwrap();
        assert_eq!(ok.status, PlanStatus::Approved);
        assert!(ok.approved_by.unwrap().starts_with("trusted:mail-rules:"));

        let big = make(vec![batch(6)]);
        assert!(
            store
                .approve_trusted_mail_rules(&big.plan_id, "sha256:x", 5)
                .is_err()
        );
        assert_eq!(
            store.load(&big.plan_id).unwrap().status,
            PlanStatus::PendingApproval
        );

        let undo = store
            .create(
                "default",
                &profile,
                PlanProposal {
                    schema_version: "1.0".to_string(),
                    summary: Some(format!(
                        "{} 3 Mail(s) zurück",
                        crate::mail_undo::UNDO_SUMMARY_PREFIX
                    )),
                    operations: vec![batch(4)],
                },
                600,
            )
            .unwrap();
        assert!(
            store
                .approve_trusted_mail_rules(&undo.plan_id, "sha256:x", 5)
                .is_err()
        );
        assert_eq!(
            store.load(&undo.plan_id).unwrap().status,
            PlanStatus::PendingApproval
        );

        let other = make(vec![batch(1), move_op()]);
        assert!(
            store
                .approve_trusted_mail_rules(&other.plan_id, "sha256:x", 5)
                .is_err()
        );
    }

    #[test]
    fn touch_id_approval_marks_plan_without_code() {
        let store = temp_store("touchid");
        let proposal = PlanProposal {
            schema_version: "1.0".to_string(),
            summary: Some("t".to_string()),
            operations: vec![move_op()],
        };
        let plan = store
            .create("default", &ProfileConfig::default(), proposal, 600)
            .unwrap();
        let approved = store.approve_touch_id(&plan.plan_id).unwrap();
        assert_eq!(approved.status, PlanStatus::Approved);
        assert_eq!(approved.approved_by.as_deref(), Some("human:touch_id"));
        assert!(store.approve_touch_id(&plan.plan_id).is_err());
    }

    fn mref(id: &str, subject: &str) -> MailRef {
        MailRef {
            local_id: id.to_string(),
            subject: subject.to_string(),
        }
    }

    #[test]
    fn mail_operations_require_the_subject_check() {
        let profile = ProfileConfig::default();
        let check = |op: PlanOperation| op.validate_against_profile("default", &profile);
        // Ohne Betreff: abgelehnt, auch wenn die ID stimmt.
        assert!(
            check(PlanOperation::MailMove {
                local_id: "1".to_string(),
                expected_subject: String::new(),
                account: "A".to_string(),
                from_mailbox: "INBOX".to_string(),
                to_mailbox: "Archive".to_string(),
            })
            .is_err()
        );
        assert!(
            check(PlanOperation::MailMarkRead {
                local_id: "1".to_string(),
                expected_subject: "  ".to_string(),
                account: "A".to_string(),
                mailbox: "INBOX".to_string(),
                read: true,
            })
            .is_err()
        );
        assert!(
            check(PlanOperation::MailMoveBatch {
                account: "A".to_string(),
                from_mailbox: "INBOX".to_string(),
                to_mailbox: "Archive".to_string(),
                messages: vec![mref("1", "ok"), mref("2", "")],
            })
            .is_err()
        );
        assert!(
            check(PlanOperation::MailFlag {
                account: "A".to_string(),
                mailbox: "INBOX".to_string(),
                messages: vec![mref("1", "Betreff")],
                flagged: true,
            })
            .is_ok()
        );
        // Ein altes Plan-JSON ohne `expected_subject` lässt sich lesen und wird mit Hinweis abgelehnt.
        let old: PlanOperation = serde_json::from_str(
            r#"{"action":"mail_move","local_id":"1","account":"A","from_mailbox":"INBOX","to_mailbox":"Archive"}"#,
        )
        .unwrap();
        let err = check(old).unwrap_err().to_string();
        assert!(err.contains("Betreff"));
    }

    #[test]
    fn create_mailbox_validates_name_and_scope() {
        let mut profile = ProfileConfig::default();
        let make = |name: &str| PlanOperation::MailCreateMailbox {
            account: "iCloud".to_string(),
            name: name.to_string(),
        };
        assert!(
            make("Benachrichtigungen")
                .validate_against_profile("p", &profile)
                .is_ok()
        );
        assert!(make("").validate_against_profile("p", &profile).is_err());
        assert!(make("a/b").validate_against_profile("p", &profile).is_err());
        assert_eq!(make("X").risk_level(), RiskLevel::Low);
        profile.mail.deny_mailboxes = vec!["Privat".to_string()];
        assert!(
            make("privat")
                .validate_against_profile("p", &profile)
                .is_err()
        );
        profile.mail.allow_accounts = vec!["Google".to_string()];
        assert!(make("X").validate_against_profile("p", &profile).is_err());
    }

    #[test]
    fn new_operations_validate_input_and_scope() {
        let profile = ProfileConfig::default();
        let check = |op: PlanOperation| op.validate_against_profile("default", &profile);
        let r = |id: &str| ReminderRef {
            id: id.to_string(),
            title: "t".to_string(),
        };
        assert!(
            check(PlanOperation::RemindersReschedule {
                reminders: vec![r("1")],
                due: "morgen".to_string(),
            })
            .is_err()
        );
        assert!(
            check(PlanOperation::RemindersComplete {
                reminders: vec![],
                completed: true,
            })
            .is_err()
        );
        assert!(
            check(PlanOperation::CalendarCreateEvent(NewEvent {
                title: "x".to_string(),
                start: "2026-12-03T15:00".to_string(),
                end: Some("2026-12-03T14:00".to_string()),
                ..Default::default()
            }))
            .is_err()
        );
        assert!(
            check(PlanOperation::CalendarCreateEvent(NewEvent {
                title: "x".to_string(),
                start: "2026-12-03T14:00".to_string(),
                end: Some("2026-12-03T15:00".to_string()),
                ..Default::default()
            }))
            .is_ok()
        );
        assert!(
            check(PlanOperation::MailSaveAttachments {
                account: "A".to_string(),
                mailbox: "INBOX".to_string(),
                messages: vec![mref("1", "S")],
                destination: "~/Library/x".to_string(),
                ext: vec![],
            })
            .is_err()
        );
        assert!(
            check(PlanOperation::PhotosImport {
                source_dir: "/etc".to_string(),
                album: None,
                recursive: false,
            })
            .is_err()
        );
    }

    fn create_folder_op(name: &str) -> PlanOperation {
        PlanOperation::NotesCreateFolder {
            account: None,
            name: name.to_string(),
            parent_folder: None,
        }
    }

    fn move_op() -> PlanOperation {
        PlanOperation::NotesMove {
            note_id: "x-coredata://1".to_string(),
            expected_revision: None,
            destination_folder: "Archiv".to_string(),
            destination_account: None,
        }
    }

    fn create_with(preset: Preset, ops: Vec<PlanOperation>) -> StoredPlan {
        let store = temp_store(&format!("preset-{}-{}", preset.name(), ops.len()));
        let profile = ProfileConfig {
            preset,
            ..ProfileConfig::default()
        };
        let proposal = PlanProposal {
            schema_version: "1.0".to_string(),
            summary: None,
            operations: ops,
        };
        store.create("default", &profile, proposal, 600).unwrap()
    }

    #[test]
    fn presets_decide_auto_approval() {
        // strict: nichts automatisch
        let p = create_with(Preset::Strict, vec![create_folder_op("A")]);
        assert_eq!(p.status, PlanStatus::PendingApproval);
        assert_eq!(p.approved_by, None);

        // balanced: risikoarme Anlege-Aktion automatisch …
        let p = create_with(Preset::Balanced, vec![create_folder_op("A")]);
        assert_eq!(p.status, PlanStatus::Approved);
        assert_eq!(p.approved_by.as_deref(), Some("preset:balanced"));
        // … Verschieben nicht …
        let p = create_with(Preset::Balanced, vec![move_op()]);
        assert_eq!(p.status, PlanStatus::PendingApproval);
        // … und mehr als 5 Operationen auch nicht
        let many = (0..6).map(|i| create_folder_op(&format!("F{i}"))).collect();
        let p = create_with(Preset::Balanced, many);
        assert_eq!(p.status, PlanStatus::PendingApproval);

        // open: Verschieben automatisch, auch in großen Mengen
        let many_moves = (0..8).map(|_| move_op()).collect();
        let p = create_with(Preset::Open, many_moves);
        assert_eq!(p.status, PlanStatus::Approved);
        assert_eq!(p.approved_by.as_deref(), Some("preset:open"));
    }

    #[test]
    fn open_preset_still_requires_approval_for_shortcuts() {
        let store = temp_store("open-shortcuts");
        let mut profile = ProfileConfig {
            preset: Preset::Open,
            ..ProfileConfig::default()
        };
        profile.shortcuts.allow.push("Office Focus".to_string());
        let proposal = PlanProposal {
            schema_version: "1.0".to_string(),
            summary: None,
            operations: vec![PlanOperation::ShortcutsRun {
                name: "Office Focus".to_string(),
                input: None,
            }],
        };
        let p = store.create("default", &profile, proposal, 600).unwrap();
        assert_eq!(p.status, PlanStatus::PendingApproval);
    }

    #[test]
    fn action_risk_catalog_matches_operations() {
        let samples = vec![
            create_folder_op("A"),
            move_op(),
            PlanOperation::ShortcutsRun {
                name: "X".to_string(),
                input: None,
            },
            PlanOperation::PhotosExport {
                media_ids: vec!["A".to_string()],
                destination: "~/Pictures/Export".to_string(),
                originals: true,
                sidecar: SidecarFormat::None,
                convert: None,
                label: None,
            },
            PlanOperation::FilesTrash {
                paths: vec!["~/Downloads/a.zip".to_string()],
                label: None,
            },
            PlanOperation::MailFlag {
                account: "A".to_string(),
                mailbox: "INBOX".to_string(),
                messages: vec![mref("1", "S")],
                flagged: true,
            },
            PlanOperation::MailMoveBatch {
                account: "A".to_string(),
                from_mailbox: "INBOX".to_string(),
                to_mailbox: "Archive".to_string(),
                messages: vec![mref("1", "S")],
            },
            PlanOperation::MailSaveAttachments {
                account: "A".to_string(),
                mailbox: "INBOX".to_string(),
                messages: vec![mref("1", "S")],
                destination: "~/Documents/x".to_string(),
                ext: Vec::new(),
            },
            PlanOperation::RemindersComplete {
                reminders: vec![ReminderRef {
                    id: "1".to_string(),
                    title: "t".to_string(),
                }],
                completed: true,
            },
            PlanOperation::RemindersReschedule {
                reminders: vec![ReminderRef {
                    id: "1".to_string(),
                    title: "t".to_string(),
                }],
                due: "2026-12-24T09:00".to_string(),
            },
            PlanOperation::RemindersMove {
                reminders: vec![ReminderRef {
                    id: "1".to_string(),
                    title: "t".to_string(),
                }],
                to_list: "L".to_string(),
            },
            PlanOperation::CalendarCreateEvent(NewEvent::default()),
            PlanOperation::CalendarUpdateEvent(EventChange::default()),
            PlanOperation::CalendarDeleteEvent(EventRemoval::default()),
            PlanOperation::RemindersCreate(NewReminder::default()),
            PlanOperation::PhotosImport {
                source_dir: "~/Pictures/in".to_string(),
                album: None,
                recursive: false,
            },
        ];
        for op in samples {
            let action = serde_json::to_value(&op).unwrap()["action"]
                .as_str()
                .unwrap()
                .to_string();
            let (_, risk) = ACTION_RISKS
                .iter()
                .find(|(name, _)| *name == action)
                .expect("action in catalog");
            assert_eq!(*risk, op.risk_level());
        }
    }

    #[test]
    fn unset_new_fields_keep_the_hash_of_older_plans() {
        for raw in [
            r#"{"action":"calendar_create_event","calendar":null,"title":"x","start":"2026-12-03T14:00","end":"2026-12-03T15:00","location":null,"notes":null}"#,
            r#"{"action":"reminders_create","list":null,"title":"x","notes":null}"#,
        ] {
            let op: PlanOperation = serde_json::from_str(raw).unwrap();
            assert_eq!(serde_json::to_string(&op).unwrap(), raw);
        }
    }

    #[test]
    fn deleting_an_event_always_needs_approval() {
        let op = PlanOperation::CalendarDeleteEvent(EventRemoval::default());
        for preset in [Preset::Strict, Preset::Balanced, Preset::Open] {
            assert!(!preset_auto_approves(
                preset,
                op.risk_level(),
                std::slice::from_ref(&op)
            ));
        }
        assert_eq!(op.reversibility(), Reversibility::Irreversible);
    }

    #[test]
    fn blocks_denied_folder_in_plan() {
        let store = temp_store("scope");
        let profile = ProfileConfig::default();
        let proposal = PlanProposal {
            schema_version: "1.0".to_string(),
            summary: None,
            operations: vec![PlanOperation::NotesMove {
                note_id: "x-coredata://123".to_string(),
                expected_revision: None,
                destination_folder: "Passwörter".to_string(),
                destination_account: None,
            }],
        };
        let err = store
            .create("default", &profile, proposal, 600)
            .unwrap_err();
        assert_eq!(err.code(), "SCOPE_DENIED");
    }

    #[test]
    fn shortcuts_run_requires_explicit_allowlist() {
        let store = temp_store("shortcuts");
        let mut profile = ProfileConfig::default();
        let proposal = PlanProposal {
            schema_version: "1.0".to_string(),
            summary: Some("Fokus-Szene".to_string()),
            operations: vec![PlanOperation::ShortcutsRun {
                name: "Office Focus".to_string(),
                input: None,
            }],
        };

        let err = store
            .create("default", &profile, proposal.clone(), 600)
            .unwrap_err();
        assert_eq!(err.code(), "SCOPE_DENIED");

        profile.shortcuts.allow.push("Office Focus".to_string());
        let ok = store.create("default", &profile, proposal, 600).unwrap();
        assert_eq!(ok.risk_level, RiskLevel::High);
        assert_eq!(ok.reversibility, Reversibility::Irreversible);
    }

    #[test]
    fn plan_lock_prevents_concurrent_execution() {
        let store = temp_store("lock");
        let lock1 = store.acquire_lock("plan-123").unwrap();
        let err = store.acquire_lock("plan-123").err().unwrap();
        assert_eq!(err.code(), "APPROVAL_ERROR");
        drop(lock1);
        assert!(store.acquire_lock("plan-123").is_ok());
    }

    #[test]
    fn detailed_preview_shows_full_mail_draft_body_and_notes_diff() {
        let draft = PlanOperation::MailCreateDraft {
            account: Some("Exchange".to_string()),
            to: vec!["billing@acme.example".to_string()],
            cc: vec![],
            subject: "Re: Invoice #42".to_string(),
            body: "Line one\nLine two".to_string(),
            signature_name: Some("Corporate".to_string()),
            reply_to_local_id: None,
        };
        let lines = draft.detailed_preview().join("\n");
        assert!(lines.contains("| Line one"));
        assert!(lines.contains("| Line two"));
        assert!(lines.contains("Signature: Corporate"));

        let note = PlanOperation::NotesAppend {
            note_id: "x-coredata://note/1".to_string(),
            expected_revision: Some("sha256:abc".to_string()),
            text: "New bullet".to_string(),
        };
        let note_lines = note.detailed_preview().join("\n");
        assert!(note_lines.contains("+ New bullet"));
    }

    #[test]
    fn photos_export_checks_destination_and_options() {
        let store = temp_store("photos");
        let profile = ProfileConfig::default();
        let op = |destination: &str, convert: Option<PhotoConvert>| PlanProposal {
            schema_version: "1.0".to_string(),
            summary: None,
            operations: vec![PlanOperation::PhotosExport {
                media_ids: vec!["ABC/L0/001".to_string()],
                destination: destination.to_string(),
                originals: true,
                sidecar: SidecarFormat::Both,
                convert,
                label: Some("Belege".to_string()),
            }],
        };

        let err = store
            .create("default", &profile, op("~/Library/Mail", None), 600)
            .unwrap_err();
        assert_eq!(err.code(), "SCOPE_DENIED");

        let bad_quality = PhotoConvert {
            format: ImageFormat::Jpeg,
            max_size: None,
            quality: Some(0),
        };
        let err = store
            .create(
                "default",
                &profile,
                op("~/Pictures/Export", Some(bad_quality)),
                600,
            )
            .unwrap_err();
        assert_eq!(err.code(), "PLAN_ERROR");

        let plan = store
            .create("default", &profile, op("~/Pictures/Export", None), 600)
            .unwrap();
        // Medium-Risiko: unter `balanced` ist eine Freigabe nötig.
        assert_eq!(plan.risk_level, RiskLevel::Medium);
        assert_eq!(plan.status, PlanStatus::PendingApproval);
    }
}
