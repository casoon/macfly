use std::io::{self, BufRead, Write};

use macfly_adapters::calendar::{CalendarAdapter, RemindersAdapter};
use macfly_adapters::contacts::ContactsAdapter;
use macfly_adapters::context::{
    build_daily_brief, build_meeting_prep, build_person_context, build_weekly_review,
};
use macfly_adapters::executor::apply_approved_plan;
use macfly_adapters::mail::{ListMailQuery, MailAdapter};
use macfly_adapters::music::MusicAdapter;
use macfly_adapters::notes::{ListNotesQuery, NotesAdapter};
use macfly_adapters::photos::PhotosAdapter;
use macfly_adapters::safari::SafariAdapter;
use macfly_adapters::shortcuts::ShortcutsAdapter;
use macfly_core::config::{Config, ProfileConfig};
use macfly_core::error::MacflyError;
use macfly_core::journal::AuditJournal;
use macfly_core::plan::{PlanProposal, PlanStore};
use serde_json::{Value, json};

const LATEST_PROTOCOL_VERSION: &str = "2026-07-28";
const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &[
    "2026-07-28",
    "2025-11-25",
    "2025-06-18",
    "2025-03-26",
    "2024-11-05",
];

fn negotiate_protocol_version(requested: Option<&str>) -> &'static str {
    if let Some(req) = requested {
        for &supported in SUPPORTED_PROTOCOL_VERSIONS {
            if supported == req {
                return supported;
            }
        }
    }
    LATEST_PROTOCOL_VERSION
}

/// Dünner MCP-Server über `stdio` (JSON-RPC 2.0).
/// Sicherheitsdesign: Exponiert Read-Tools sowie `plan_create` / `plan_inspect` / `plan_apply`.
/// `plan_approve` ist absichtlich NICHT über MCP erreichbar: Freigaben kommen nur von der
/// Sicherheitsstufe des Profils oder von einem Menschen im Terminal. `plan_apply` führt
/// ausschließlich bereits freigegebene Pläne aus.
pub fn run_mcp_server(
    cfg: &Config,
    profile_name: &str,
    profile: &ProfileConfig,
) -> Result<(), MacflyError> {
    serve_stdio(&|name, args| {
        dispatch_tool(cfg, profile_name, profile, name, args).map_err(|e| e.to_envelope_value())
    })
}

/// Wie `run_mcp_server`, aber jeder Tool-Aufruf geht an den Broker (`macfly broker serve`):
/// Dieser Prozess braucht dann selbst keine macOS-Rechte.
pub fn run_mcp_server_via_broker(socket: &std::path::Path) -> Result<(), MacflyError> {
    serve_stdio(&|name, args| crate::broker::call_tool(socket, name, args))
}

/// Ergebnis eines Tool-Aufrufs: die Nutzlast oder der Fehler-Umschlag (JSON).
type ToolOutcome = Result<Value, Value>;

fn serve_stdio(call: &dyn Fn(&str, &Value) -> ToolOutcome) -> Result<(), MacflyError> {
    let stdin = io::stdin();
    let mut stdout = io::stdout();

    for line in stdin.lock().lines() {
        let line = line?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                let err_resp = json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": { "code": -32700, "message": format!("Parse error: {e}") }
                });
                writeln!(stdout, "{err_resp}")?;
                stdout.flush()?;
                continue;
            }
        };

        let id = req.get("id").cloned();
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        // Benachrichtigungen (ohne id) erwarten keine Antwort
        if id.is_none() {
            continue;
        }

        let response = match method {
            "initialize" => {
                let requested_ver = params.get("protocolVersion").and_then(Value::as_str);
                let negotiated = negotiate_protocol_version(requested_ver);
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "protocolVersion": negotiated,
                        "capabilities": { "tools": { "listChanged": false } },
                        "instructions": server_instructions(),
                        "serverInfo": {
                            "name": "macfly",
                            "version": env!("CARGO_PKG_VERSION")
                        }
                    }
                })
            }
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tool_definitions() }
            }),
            "tools/call" => {
                let tool_name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                match call(tool_name, &args) {
                    Ok(payload) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{
                                "type": "text",
                                "text": serde_json::to_string_pretty(&payload)?
                            }],
                            "isError": false
                        }
                    }),
                    Err(envelope) => json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{
                                "type": "text",
                                "text": serde_json::to_string_pretty(&envelope)?
                            }],
                            "isError": true
                        }
                    }),
                }
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": format!("Method not found: {method}") }
            }),
        };

        writeln!(stdout, "{response}")?;
        stdout.flush()?;
    }

    Ok(())
}

/// Einführung, die MCP-Clients beim Verbinden an den Agenten weiterreichen: Was MacFly kann,
/// wie Änderungen ablaufen und wie die Plan-Operationen aufgebaut sind.
fn server_instructions() -> String {
    format!(
        "MacFly: safe, read-first access to Apple Notes, Mail, Contacts, Calendar, Reminders, \
Safari, Photos, Music and Shortcuts on this Mac. Writes never happen directly: build a plan with \
`plan_create`, the user approves it in their terminal, then it is applied. Call `plan_schema` for \
the exact fields of every operation.\n\n{}\n{}",
        macfly_core::plan_schema::WORKFLOW_GUIDE,
        macfly_core::plan_schema::render_operations_overview()
    )
}

fn tool_definitions() -> Value {
    let mut tools = raw_tool_definitions();
    if let Some(arr) = tools.as_array_mut() {
        for tool in arr {
            let name = tool.get("name").and_then(Value::as_str).unwrap_or("");
            let writes = name == "plan_create" || name == "plan_apply";
            let annotations = json!({
                "readOnlyHint": !writes,
                "destructiveHint": name == "plan_apply",
                "idempotentHint": !writes,
                "openWorldHint": false
            });
            if let Some(obj) = tool.as_object_mut() {
                obj.insert("annotations".to_string(), annotations);
            }
        }
    }
    tools
}

fn raw_tool_definitions() -> Value {
    json!([
        {
            "name": "notes_overview",
            "description": "Übersicht aller Apple Notes Accounts und Ordner (inkl. Hierarchiepfad und Notizanzahl).",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "notes_audit",
            "description": "Aufräum-Audit für Apple Notes: leere Ordner, 1-Notiz-Ordner, doppelte Ordnernamen, doppelte Titel und älteste Notizen.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "notes_list",
            "description": "Listet oder sucht Apple Notes Metadaten (gefiltert durch Profil-Policy).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "account": { "type": "string" },
                    "folder": { "type": "string" },
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "default": 50 }
                }
            }
        },
        {
            "name": "notes_read",
            "description": "Liest eine einzelne Apple Note inkl. DLP-Redaction, Fidelity-Info und Revisions-Hash.",
            "inputSchema": {
                "type": "object",
                "required": ["id"],
                "properties": { "id": { "type": "string" } }
            }
        },
        {
            "name": "mail_overview",
            "description": "Übersicht über Apple Mail Konten, Postfächer (inkl. Ungelesen-Zähler) und Signaturen.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "mail_list",
            "description": "Listet oder sucht E-Mails in Apple Mail (Default: INBOX). ACHTUNG: Durchsucht nur die neuesten `scan_limit` Mails des Postfachs (Default 150) und wendet darauf `unread_only`/`query` an; bei großen Postfächern fehlen sonst ältere Treffer (Vergleich mit dem Zähler aus `mail_overview`). `query` sucht in Betreff und Absender (z. B. `github.com`). Jede Mail liefert `local_id` und `subject`, beide werden für Mail-Operationen in `plan_create` gebraucht. Postfachnamen je Konto stehen in `mail_overview`.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "account": { "type": "string", "description": "Kontoname aus mail_overview, z. B. iCloud" },
                    "mailbox": { "type": "string", "default": "INBOX", "description": "Postfachname wie in mail_overview (je Konto verschieden, z. B. Archive/Archiv)" },
                    "unread_only": { "type": "boolean", "default": false },
                    "query": { "type": "string", "description": "Suchtext in Betreff und Absender" },
                    "limit": { "type": "integer", "default": 25, "description": "Maximale Anzahl Treffer" },
                    "scan_limit": { "type": "integer", "default": 150, "description": "Wie viele der neuesten Mails des Postfachs geprüft werden" }
                }
            }
        },
        {
            "name": "mail_read",
            "description": "Liest eine E-Mail per local_id (DLP-redaktiert und als untrusted_external markiert).",
            "inputSchema": {
                "type": "object",
                "required": ["local_id"],
                "properties": {
                    "local_id": { "type": "string" },
                    "account": { "type": "string" },
                    "mailbox": { "type": "string" }
                }
            }
        },
        {
            "name": "calendar_events",
            "description": "Liest kommende Termine der nächsten N Tage aus Apple Calendar, auch die Vorkommen von Serien. Zeiten lokal mit UTC-Abstand; `uid` ist die Kennung für calendar_update_event und calendar_delete_event.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "days": { "type": "integer", "default": 7 },
                    "calendar": { "type": "string" },
                    "limit": { "type": "integer", "default": 50 }
                }
            }
        },
        {
            "name": "calendar_list",
            "description": "Listet die Kalender mit Schreibrecht (`writable`); `default` markiert das Ziel neuer Termine ohne Kalenderangabe.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "reminders_list",
            "description": "Liest offene Erinnerungen (optional nur überfällige) aus Apple Reminders.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "list": { "type": "string" },
                    "overdue_only": { "type": "boolean", "default": false },
                    "limit": { "type": "integer", "default": 50 }
                }
            }
        },
        {
            "name": "shortcuts_list",
            "description": "Listet verfügbare macOS-Kurzbefehle inkl. Allowlist-Status (`allowed_by_policy`). Ausführung erfolgt nur über `plan_create` (`shortcuts_run`) + menschliche Freigabe.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "contacts_search",
            "description": "Sucht oder listet Kontakte aus Apple Contacts (Name, Firma, E-Mails, Telefonnummern).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "default": 50 }
                }
            }
        },
        {
            "name": "contacts_audit",
            "description": "Prüft Apple Contacts auf doppelte Namen, doppelte E-Mail-Adressen und Kontakte ohne E-Mail/Telefon.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "safari_tabs",
            "description": "Listet alle aktuell offenen Safari-Tabs (Titel & URL), optional gefiltert nach Suchbegriff.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" }
                }
            }
        },
        {
            "name": "music_playlists",
            "description": "Listet die Playlists in Apple Music (Typ playlist/smart/folder, Anzahl Titel). Befüllt wird nur über `plan_create` (`music_playlist_add`).",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "music_tracks",
            "description": "Listet Titel der Mediathek oder einer Playlist mit persistenter Track-ID (für `music_playlist_add`), Interpret, Album, Genre, Jahr.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "playlist": { "type": "string" },
                    "limit": { "type": "integer", "default": 100 }
                }
            }
        },
        {
            "name": "music_stats",
            "description": "Hörstatistik aus den Zählern der Apple-Music-Mediathek: Top-Titel/-Interpreten/-Alben/-Genres, meist übersprungen, früher oft gehört aber seit `stale_days` nicht mehr, nie gespielt. Kein Hörverlauf mit Zeitpunkten.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "top": { "type": "integer", "default": 20 },
                    "stale_days": { "type": "integer", "default": 365 }
                }
            }
        },
        {
            "name": "photos_albums",
            "description": "Listet die Alben in Apple Photos mit Anzahl der Fotos. Exportiert wird nur über `plan_create` (`photos_export`).",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "photos_list",
            "description": "Listet Fotos und Videos aus Apple Photos mit Metadaten (ID, Dateiname, Titel, Beschreibung, Datum, Schlagwörter, Ort), neueste zuerst. Filter: `album`, `keyword`, `since` (JJJJ-MM-TT). Die `id` wird für `photos_export` benötigt.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "album": { "type": "string" },
                    "keyword": { "type": "string" },
                    "since": { "type": "string" },
                    "limit": { "type": "integer", "default": 50 }
                }
            }
        },
        {
            "name": "context_daily_brief",
            "description": "4-App Morgen-/Tagesbriefing: Termine (48h), offene Erinnerungen, ungelesene E-Mails und kürzlich geänderte Notizen.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "context_person",
            "description": "360°-Kunden-/Personen-Dossier über Contacts, Mail, Notes, Calendar und Reminders.",
            "inputSchema": {
                "type": "object",
                "required": ["query"],
                "properties": {
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "default": 10 }
                }
            }
        },
        {
            "name": "context_meeting_prep",
            "description": "Bereitet den nächsten oder einen gesuchten Kalendertermin mit passenden Kontakten, E-Mails und Notizen vor.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "query": { "type": "string" }
                }
            }
        },
        {
            "name": "context_weekly_review",
            "description": "Wochenrückblick über geänderte Notizen, ungelesene Mails, überfällige Erinnerungen, Termine (7d) und offene Safari-Tabs.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "plan_create",
            "description": "Erstellt einen geprüften Änderungsplan; alle Änderungen an Notes, Mail, Reminders, Calendar, Photos, Music, Shortcuts und Dateien laufen nur hierüber. Führt NICHT direkt aus. Aufbau: {\"summary\": \"...\", \"operations\": [{\"action\": \"mail_move_batch\", ...}]}. Die Felder jeder Operation liefert `plan_schema` (Aktionen: notes_create, notes_create_folder, notes_append, notes_move, notes_move_folder_contents, notes_delete_empty_folder, mail_create_draft, mail_create_mailbox, mail_mark_read, mail_move, mail_move_batch, mail_flag, mail_save_attachments, reminders_create/complete/reschedule/move, calendar_create_event, calendar_update_event, calendar_delete_event, photos_export, photos_import, music_playlist_add, shortcuts_run, files_trash). Mail-Operationen brauchen immer `local_id` UND `subject` aus `mail_list`; viele Mails gehören in EINE `mail_move_batch`-Operation. Je nach Sicherheitsstufe des Profils ist der Plan sofort freigegeben (status `approved`, dann `plan_apply` aufrufen) oder wartet auf die Freigabe des Nutzers im Terminal (status `pending_approval`, dann dem Nutzer `macfly plan approve <plan_id>` nennen; die Freigabe führt den Plan sofort aus). Enthält der Plan `warnings`, zeige sie dem Nutzer vor dem Ausführen. Pläne verfallen nach 15 Minuten.",
            "inputSchema": {
                "type": "object",
                "required": ["operations"],
                "properties": {
                    "summary": { "type": "string" },
                    "operations": { "type": "array", "items": { "type": "object" } }
                }
            }
        },
        {
            "name": "plan_schema",
            "description": "Beschreibt die Operationen für `plan_create`: Felder mit Typ und Pflichtangabe, Risikostufe, Hinweise und ein vollständiges Beispiel je Aktion. Ohne `action` alle Operationen, mit `action` nur diese. Zuerst aufrufen, wenn du einen Plan baust.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "description": "Optional: eine Aktion wie mail_move_batch" }
                }
            }
        },
        {
            "name": "plan_apply",
            "description": "Führt einen bereits freigegebenen Änderungsplan aus (status `approved`, durch Sicherheitsstufe oder Nutzer). Nicht freigegebene Pläne werden abgelehnt. Mit `resume: true` wird ein teilweise ausgeführter Plan fortgesetzt.",
            "inputSchema": {
                "type": "object",
                "required": ["plan_id"],
                "properties": {
                    "plan_id": { "type": "string" },
                    "resume": { "type": "boolean" }
                }
            }
        },
        {
            "name": "plan_inspect",
            "description": "Zeigt Status, Hash und Vorschau eines gespeicherten Änderungsplans.",
            "inputSchema": {
                "type": "object",
                "required": ["plan_id"],
                "properties": { "plan_id": { "type": "string" } }
            }
        }
    ])
}

pub(crate) fn dispatch_tool(
    cfg: &Config,
    profile_name: &str,
    profile: &ProfileConfig,
    name: &str,
    args: &Value,
) -> Result<Value, MacflyError> {
    let notes = NotesAdapter::new(cfg.script_timeout_secs);
    let mail = MailAdapter::new(cfg.script_timeout_secs);

    match name {
        "notes_overview" => Ok(serde_json::to_value(
            notes.overview(profile_name, profile)?,
        )?),
        "notes_audit" => Ok(serde_json::to_value(notes.audit(profile_name, profile)?)?),
        "notes_list" => {
            let q = ListNotesQuery {
                account: args
                    .get("account")
                    .and_then(Value::as_str)
                    .map(String::from),
                folder: args.get("folder").and_then(Value::as_str).map(String::from),
                query: args.get("query").and_then(Value::as_str).map(String::from),
                limit: args.get("limit").and_then(Value::as_u64).unwrap_or(50) as usize,
            };
            Ok(serde_json::to_value(notes.list(
                profile_name,
                profile,
                &q,
            )?)?)
        }
        "notes_read" => {
            let id = args
                .get("id")
                .and_then(Value::as_str)
                .ok_or_else(|| MacflyError::PlanError("Parameter `id` fehlt".to_string()))?;
            Ok(serde_json::to_value(notes.read(
                profile_name,
                profile,
                id,
                false,
                false,
            )?)?)
        }
        "mail_overview" => Ok(serde_json::to_value(mail.overview(profile_name, profile)?)?),
        "mail_list" => {
            let q = ListMailQuery {
                account: args
                    .get("account")
                    .and_then(Value::as_str)
                    .map(String::from),
                mailbox: args
                    .get("mailbox")
                    .and_then(Value::as_str)
                    .map(String::from),
                unread_only: args
                    .get("unread_only")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                query: args.get("query").and_then(Value::as_str).map(String::from),
                limit: args.get("limit").and_then(Value::as_u64).unwrap_or(25) as usize,
                scan_limit: args
                    .get("scan_limit")
                    .and_then(Value::as_u64)
                    .unwrap_or(150) as usize,
                with_unsubscribe: false,
            };
            Ok(serde_json::to_value(mail.list(
                profile_name,
                profile,
                &q,
            )?)?)
        }
        "mail_read" => {
            let local_id = args
                .get("local_id")
                .and_then(Value::as_str)
                .ok_or_else(|| MacflyError::PlanError("Parameter `local_id` fehlt".to_string()))?;
            let acc = args.get("account").and_then(Value::as_str);
            let mb = args.get("mailbox").and_then(Value::as_str);
            Ok(serde_json::to_value(mail.read(
                profile_name,
                profile,
                local_id,
                acc,
                mb,
                false,
            )?)?)
        }
        "calendar_events" => {
            let cal = CalendarAdapter::new(cfg.script_timeout_secs);
            let days = args.get("days").and_then(Value::as_u64).unwrap_or(7) as u32;
            let filter = args.get("calendar").and_then(Value::as_str);
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(50) as usize;
            Ok(serde_json::to_value(cal.events(days, filter, limit)?)?)
        }
        "calendar_list" => {
            let cal = CalendarAdapter::new(cfg.script_timeout_secs);
            Ok(json!({ "schema_version": "1.0", "calendars": cal.list()? }))
        }
        "reminders_list" => {
            let rem = RemindersAdapter::new(cfg.script_timeout_secs);
            let filter = args.get("list").and_then(Value::as_str);
            let overdue = args
                .get("overdue_only")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(50) as usize;
            Ok(serde_json::to_value(rem.list(filter, overdue, limit)?)?)
        }
        "shortcuts_list" => {
            let sc = ShortcutsAdapter::new(cfg.script_timeout_secs);
            Ok(serde_json::to_value(sc.list(profile_name, profile)?)?)
        }
        "contacts_search" => {
            let ct = ContactsAdapter::new(cfg.script_timeout_secs);
            let query = args.get("query").and_then(Value::as_str);
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(50) as usize;
            Ok(serde_json::to_value(ct.list(query, limit)?)?)
        }
        "contacts_audit" => {
            let ct = ContactsAdapter::new(cfg.script_timeout_secs);
            Ok(serde_json::to_value(ct.audit()?)?)
        }
        "safari_tabs" => {
            let sf = SafariAdapter::new(cfg.script_timeout_secs);
            let query = args.get("query").and_then(Value::as_str);
            Ok(serde_json::to_value(sf.tabs(query)?)?)
        }
        "music_playlists" => Ok(serde_json::to_value(
            MusicAdapter::new(cfg.script_timeout_secs).playlists()?,
        )?),
        "music_tracks" => {
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(100) as usize;
            let playlist = args.get("playlist").and_then(Value::as_str);
            Ok(serde_json::to_value(
                MusicAdapter::new(cfg.script_timeout_secs).tracks(playlist, limit)?,
            )?)
        }
        "music_stats" => {
            let top = args.get("top").and_then(Value::as_u64).unwrap_or(20) as usize;
            let stale = args
                .get("stale_days")
                .and_then(Value::as_u64)
                .unwrap_or(365);
            Ok(serde_json::to_value(
                MusicAdapter::new(cfg.script_timeout_secs).stats(top, stale)?,
            )?)
        }
        "photos_albums" => {
            let ph = PhotosAdapter::new(cfg.script_timeout_secs);
            Ok(serde_json::to_value(ph.albums()?)?)
        }
        "photos_list" => {
            let ph = PhotosAdapter::new(cfg.script_timeout_secs);
            let text = |key: &str| args.get(key).and_then(Value::as_str);
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(50) as usize;
            Ok(serde_json::to_value(ph.list(
                profile,
                text("album"),
                text("keyword"),
                text("since"),
                limit,
            )?)?)
        }
        "context_daily_brief" => Ok(serde_json::to_value(build_daily_brief(
            profile_name,
            profile,
            cfg.script_timeout_secs,
            10,
            10,
        ))?),
        "context_person" => {
            let q = args
                .get("query")
                .and_then(Value::as_str)
                .ok_or_else(|| MacflyError::PlanError("Parameter `query` fehlt".to_string()))?;
            let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(10) as usize;
            Ok(serde_json::to_value(build_person_context(
                profile_name,
                profile,
                cfg.script_timeout_secs,
                q,
                limit,
            ))?)
        }
        "context_meeting_prep" => {
            let q = args.get("query").and_then(Value::as_str);
            Ok(serde_json::to_value(build_meeting_prep(
                profile_name,
                profile,
                cfg.script_timeout_secs,
                q,
            ))?)
        }
        "context_weekly_review" => Ok(serde_json::to_value(build_weekly_review(
            profile_name,
            profile,
            cfg.script_timeout_secs,
        ))?),
        "plan_create" => {
            let proposal: PlanProposal = serde_json::from_value(args.clone())?;
            let store = PlanStore::default_store();
            let stored = store.create(profile_name, profile, proposal, 900)?;
            let stored = CalendarAdapter::new(cfg.script_timeout_secs)
                .warn_about_duplicates(&store, stored)?;
            Ok(serde_json::to_value(stored.for_output(&profile.dlp))?)
        }
        "plan_schema" => {
            let action = args.get("action").and_then(Value::as_str);
            macfly_core::plan_schema::schema_json(action).ok_or_else(|| {
                MacflyError::PlanError(format!(
                    "Unbekannte Aktion `{}`. Bekannt: {}",
                    action.unwrap_or(""),
                    macfly_core::plan_schema::action_names().join(", ")
                ))
            })
        }
        "plan_inspect" => {
            let plan_id = args
                .get("plan_id")
                .and_then(Value::as_str)
                .ok_or_else(|| MacflyError::PlanError("Parameter `plan_id` fehlt".to_string()))?;
            let store = PlanStore::default_store();
            let stored = store.load(plan_id)?;
            Ok(serde_json::to_value(stored.for_output(&profile.dlp))?)
        }
        "plan_apply" => {
            let plan_id = args
                .get("plan_id")
                .and_then(Value::as_str)
                .ok_or_else(|| MacflyError::PlanError("Parameter `plan_id` fehlt".to_string()))?;
            let resume = args.get("resume").and_then(Value::as_bool).unwrap_or(false);
            let report = apply_approved_plan(
                &PlanStore::default_store(),
                &AuditJournal::default_journal(),
                plan_id,
                profile_name,
                profile,
                cfg.script_timeout_secs,
                resume,
            )?;
            Ok(serde_json::to_value(report)?)
        }
        _ => Err(MacflyError::NotFound(format!(
            "Unbekanntes MCP-Tool '{name}'"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_protocol_negotiation_supports_latest_and_legacy() {
        assert_eq!(negotiate_protocol_version(Some("2026-07-28")), "2026-07-28");
        assert_eq!(negotiate_protocol_version(Some("2025-11-25")), "2025-11-25");
        assert_eq!(negotiate_protocol_version(Some("2024-11-05")), "2024-11-05");
        assert_eq!(negotiate_protocol_version(None), LATEST_PROTOCOL_VERSION);
        assert_eq!(
            negotiate_protocol_version(Some("2099-01-01")),
            LATEST_PROTOCOL_VERSION
        );
    }

    #[test]
    fn instructions_explain_workflow_and_stay_compact() {
        let text = server_instructions();
        assert!(text.contains("plan_create"));
        assert!(text.contains("plan_schema"));
        assert!(text.contains("pending_approval"));
        assert!(text.contains("mail_move_batch"));
        assert!(text.contains("scan_limit"));
        assert!(text.len() < 9_000, "instructions too long: {}", text.len());
    }

    #[test]
    fn mcp_tools_have_annotations_and_never_expose_approve() {
        let tools = tool_definitions();
        let arr = tools.as_array().expect("tools must be an array");
        assert_eq!(arr.len(), 27);
        for tool in arr {
            let name = tool["name"].as_str().unwrap();
            assert_ne!(name, "plan_approve");
            let ann = tool["annotations"]
                .as_object()
                .expect("every MCP tool must carry annotations");
            assert_eq!(ann["destructiveHint"].as_bool(), Some(name == "plan_apply"));
            if name == "plan_create" || name == "plan_apply" {
                assert_eq!(ann["readOnlyHint"].as_bool(), Some(false));
            } else {
                assert_eq!(ann["readOnlyHint"].as_bool(), Some(true));
            }
        }
    }
}
