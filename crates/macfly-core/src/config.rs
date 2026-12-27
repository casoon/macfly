use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::MacflyError;
use crate::names::{fold, is_within, same_name};
use crate::plan_text::Lang;

/// Single Point of Truth: `~/.config/macfly/config.json` (oder `$MACFLY_CONFIG`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_schema_version")]
    pub schema_version: String,
    /// Sprache der Ausgaben: `en` (Standard) oder `de`.
    #[serde(default)]
    pub language: Lang,
    #[serde(default = "default_profile_name")]
    pub default_profile: String,
    #[serde(default = "default_timeout_secs")]
    pub script_timeout_secs: u64,
    #[serde(default = "default_profiles")]
    pub profiles: BTreeMap<String, ProfileConfig>,
}

/// Vorkonfigurierte Sicherheitsstufe: legt fest, welche Änderungspläne ohne menschliche Freigabe laufen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    /// Jede Änderung braucht eine menschliche Freigabe.
    Strict,
    /// Risikoarme Anlege-Aktionen (bis 5 Operationen) laufen automatisch.
    #[default]
    Balanced,
    /// Zusätzlich Verschieben, Anhängen und Löschen leerer Ordner automatisch.
    Open,
}

impl Preset {
    pub const ALL: [Preset; 3] = [Preset::Strict, Preset::Balanced, Preset::Open];

    pub fn name(self) -> &'static str {
        match self {
            Self::Strict => "strict",
            Self::Balanced => "balanced",
            Self::Open => "open",
        }
    }

    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|p| p.name().eq_ignore_ascii_case(name.trim()))
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Strict => {
                "Jede Änderung braucht deine Freigabe im Terminal. Für sensible Postfächer und Firmenrechner."
            }
            Self::Balanced => {
                "Notizen, Ordner, Mail-Entwürfe und Erinnerungen anlegen läuft automatisch (bis 5 Operationen). Verschieben, Anhängen, Löschen und Kurzbefehle brauchen deine Freigabe."
            }
            Self::Open => {
                "Zusätzlich Verschieben, Anhängen und Löschen leerer Ordner automatisch. Für Aufräum- und Migrations-Sessions. Kurzbefehle brauchen weiter deine Freigabe."
            }
        }
    }
}

/// Wie ein Mensch einen Plan freigibt.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalMethod {
    /// Zufälligen Prüfcode im Terminal eintippen.
    #[default]
    Code,
    /// Touch ID bestätigen; ohne Touch ID fällt macfly auf den Prüfcode zurück.
    TouchId,
    /// macOS-Dialog: Touch ID, Apple Watch oder Anmeldepasswort. Auch auf Macs ohne Touch ID.
    System,
}

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct ProfileConfig {
    #[serde(default)]
    pub preset: Preset,
    #[serde(default)]
    pub approval: ApprovalMethod,
    #[serde(default)]
    pub notes: NotesScopeConfig,
    #[serde(default)]
    pub mail: MailScopeConfig,
    #[serde(default)]
    pub shortcuts: ShortcutsScopeConfig,
    #[serde(default)]
    pub dlp: DlpConfig,
    #[serde(default)]
    pub export: ExportScopeConfig,
    #[serde(default)]
    pub hygiene: HygieneScopeConfig,
}

/// Wo `hygiene` aufräumen darf (Audit und Papierkorb-Pläne).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HygieneScopeConfig {
    /// Erlaubte Ordner; es darf nur Inhalt darunter in den Papierkorb, nie der Ordner selbst.
    #[serde(default = "default_hygiene_dirs")]
    pub allow_dirs: Vec<String>,
}

fn default_hygiene_dirs() -> Vec<String> {
    vec!["~/Downloads".to_string(), "~/Desktop".to_string()]
}

impl Default for HygieneScopeConfig {
    fn default() -> Self {
        Self {
            allow_dirs: default_hygiene_dirs(),
        }
    }
}

impl HygieneScopeConfig {
    /// Erlaubte Ordner mit aufgelöstem `~`.
    pub fn roots(&self) -> Vec<PathBuf> {
        let home = dirs::home_dir();
        self.allow_dirs
            .iter()
            .filter_map(|a| match a.strip_prefix("~/") {
                Some(rest) => home.as_ref().map(|h| h.join(rest)),
                None => Some(PathBuf::from(a)),
            })
            .collect()
    }

    /// Prüft einen Pfad lexikalisch: absolut (oder `~/`), kein `..`, echt unterhalb eines erlaubten Ordners.
    pub fn check_path(&self, raw: &str) -> Result<PathBuf, MacflyError> {
        let home = dirs::home_dir();
        self.check_path_in(raw, home.as_deref())
    }

    fn check_path_in(&self, raw: &str, home: Option<&Path>) -> Result<PathBuf, MacflyError> {
        let deny = |detail: String| Err(MacflyError::ScopeDenied(detail));
        let raw = raw.trim();
        let path = if let Some(rest) = raw.strip_prefix("~/") {
            match home {
                Some(h) => h.join(rest),
                None => return deny("Home-Ordner nicht ermittelbar".to_string()),
            }
        } else {
            PathBuf::from(raw)
        };
        if !path.is_absolute() {
            return deny(format!("Pfad '{raw}' muss absolut sein"));
        }
        if path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return deny(format!("Pfad '{raw}' darf kein '..' enthalten"));
        }
        let inside = self.allow_dirs.iter().any(|a| {
            let base = match a.strip_prefix("~/") {
                Some(rest) => home.map(|h| h.join(rest)),
                None => Some(PathBuf::from(a)),
            };
            base.is_some_and(|b| path.starts_with(&b) && path != b)
        });
        if !inside {
            return deny(format!(
                "Pfad '{raw}' liegt nicht unterhalb von `hygiene.allow_dirs`"
            ));
        }
        Ok(path)
    }
}

/// Wohin Pläne Dateien schreiben dürfen (Foto-Export, später Mail-Anhänge).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExportScopeConfig {
    /// Erlaubte Zielordner. Leer: nur unterhalb des Home-Ordners, nie in `~/Library`.
    #[serde(default)]
    pub allow_dirs: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShortcutsScopeConfig {
    /// Explizite Allowlist freigegebener macOS-Kurzbefehle (Default: leer = alle gesperrt).
    #[serde(default)]
    pub allow: Vec<String>,
}

impl ShortcutsScopeConfig {
    pub fn is_allowed(&self, name: &str) -> bool {
        self.allow.iter().any(|a| same_name(a, name))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotesScopeConfig {
    /// Wenn nicht leer, sind nur diese Accounts erlaubt.
    #[serde(default)]
    pub allow_accounts: Vec<String>,
    /// Wenn nicht leer, sind nur diese Ordnernamen erlaubt.
    #[serde(default)]
    pub allow_folders: Vec<String>,
    /// Ordner, die niemals gelesen/ausgegeben werden (z. B. "Passwörter", "Privat"),
    /// samt Unterordnern und auf jeder Ebene.
    #[serde(default = "default_deny_folders")]
    pub deny_folders: Vec<String>,
    /// Passwortgeschützte Apple-Notizen standardmäßig überspringen.
    #[serde(default = "default_true")]
    pub skip_password_protected: bool,
}

// Von Hand: Ein Profil ohne `notes`-Block bekommt denselben Schutz wie eines mit leerem Block.
impl Default for NotesScopeConfig {
    fn default() -> Self {
        Self {
            allow_accounts: Vec::new(),
            allow_folders: Vec::new(),
            deny_folders: default_deny_folders(),
            skip_password_protected: true,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MailScopeConfig {
    #[serde(default)]
    pub allow_accounts: Vec<String>,
    #[serde(default)]
    pub deny_mailboxes: Vec<String>,
    /// Single Point of Truth für Footer/Signaturen: direkt aus Apple Mail beziehen.
    #[serde(default)]
    pub signature: MailSignatureConfig,
    /// Regeln für `macfly mail rules`: Mails nach Absender/Betreff/Alter in Ordner verschieben (nur per Plan).
    #[serde(default)]
    pub rules: Vec<MailRule>,
    /// Absender-Teiltexte (wie `sender_contains`): solche Mails verschiebt keine Regel.
    #[serde(default)]
    pub protect_senders: Vec<String>,
    /// Betreff-Teiltexte: Mails mit so einem Betreff verschiebt keine Regel.
    #[serde(default)]
    pub protect_subjects: Vec<String>,
    /// Rücksicht auf Apple Mail bei großen Postfächern: pausiert, wenn der Mac oder Mail ausgelastet ist.
    #[serde(default)]
    pub pacing: MailPacingConfig,
}

/// Lastabhängiges Tempo für Mail-Regeln (`mail.pacing`). Alle Werte haben Standardwerte.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MailPacingConfig {
    /// Aus: nie warten, nie pausieren.
    pub enabled: bool,
    /// Pausieren, wenn die 1-Minuten-Last je CPU-Kern darüber liegt.
    pub max_load_per_core: f64,
    /// Pausieren, wenn Mail auf eine einfache Anfrage länger als so viele Sekunden braucht.
    pub max_probe_secs: f64,
    /// Nach so vielen Sekunden Warten gibt der Lauf auf (sauberer Abbruch, kein Fehler).
    pub max_wait_secs: u64,
    /// Mindestpause zwischen zwei Verschiebe-Blöcken (wächst mit der Dauer des letzten Blocks).
    pub pause_between_blocks_secs: u64,
}

impl Default for MailPacingConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_load_per_core: 2.0,
            max_probe_secs: 5.0,
            max_wait_secs: 1800,
            pause_between_blocks_secs: 2,
        }
    }
}

/// Eine Sortierregel. Kriterien sind UND-verknüpft; innerhalb von `sender_contains`
/// bzw. `subject_contains` genügt ein Treffer. Mindestens ein Kriterium ist Pflicht.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MailRule {
    pub name: String,
    pub account: String,
    /// Quellpostfach (Default: INBOX).
    #[serde(default = "default_inbox")]
    pub mailbox: String,
    /// Absender enthält einen dieser Texte (ohne Groß-/Kleinschreibung).
    #[serde(default)]
    pub sender_contains: Vec<String>,
    /// Betreff enthält einen dieser Texte (ohne Groß-/Kleinschreibung).
    #[serde(default)]
    pub subject_contains: Vec<String>,
    /// Betreff enthält keinen dieser Texte (Ausnahme: solche Mails bleiben liegen).
    #[serde(default)]
    pub subject_excludes: Vec<String>,
    /// Nur Mails, die mindestens so viele Tage alt sind.
    #[serde(default)]
    pub older_than_days: Option<u64>,
    /// Nur bereits gelesene Mails.
    #[serde(default)]
    pub only_read: bool,
    /// `true`: nur Mails mit `List-Unsubscribe`-Header (Newsletter/Massenmail), `false`: nur ohne.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list_unsubscribe: Option<bool>,
    /// Zielpostfach im selben Konto (muss existieren).
    pub move_to: String,
}

fn default_inbox() -> String {
    "INBOX".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "kebab-case")]
pub enum MailSignatureConfig {
    /// Bezieht die Signatur direkt aus Apple Mail (kein doppelter Footer in der Config nötig).
    AppleMail {
        /// Optionaler Name der Signatur in Apple Mail; wenn None, wird die Standard-Signatur verwendet.
        #[serde(default)]
        name: Option<String>,
    },
    /// Optionaler expliziter Override, falls für KI-Antworten ein abweichender Footer gewünscht ist.
    Inline { text: String },
    /// Kein Footer anhängen.
    None,
}

impl Default for MailSignatureConfig {
    fn default() -> Self {
        Self::AppleMail { name: None }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DlpConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_dlp_rules")]
    pub redact: Vec<String>,
    #[serde(default = "default_max_body_chars")]
    pub max_body_chars: usize,
}

impl Default for DlpConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            redact: default_dlp_rules(),
            max_body_chars: default_max_body_chars(),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            schema_version: default_schema_version(),
            language: Lang::default(),
            default_profile: default_profile_name(),
            script_timeout_secs: default_timeout_secs(),
            profiles: default_profiles(),
        }
    }
}

impl Config {
    pub fn default_path() -> PathBuf {
        if let Ok(env_path) = std::env::var("MACFLY_CONFIG") {
            return PathBuf::from(env_path);
        }
        if let Some(home) = dirs::home_dir() {
            return home.join(".config").join("macfly").join("config.json");
        }
        PathBuf::from("macfly.config.json")
    }

    pub fn load_or_default(path: Option<&Path>) -> Result<(Self, PathBuf, bool), MacflyError> {
        let cfg_path = path.map(PathBuf::from).unwrap_or_else(Self::default_path);
        if !cfg_path.exists() {
            return Ok((Self::default(), cfg_path, false));
        }
        let raw = fs::read_to_string(&cfg_path).map_err(|e| MacflyError::ConfigError {
            path: cfg_path.display().to_string(),
            detail: e.to_string(),
        })?;
        let parsed: Self = serde_json::from_str(&raw).map_err(|e| MacflyError::ConfigError {
            path: cfg_path.display().to_string(),
            detail: e.to_string(),
        })?;
        Ok((parsed, cfg_path, true))
    }

    pub fn write_default(
        path: Option<&Path>,
        force: bool,
        preset: Preset,
        language: Lang,
    ) -> Result<PathBuf, MacflyError> {
        let cfg_path = path.map(PathBuf::from).unwrap_or_else(Self::default_path);
        if cfg_path.exists() && !force {
            return Err(MacflyError::ConfigError {
                path: cfg_path.display().to_string(),
                detail: "Config existiert bereits (nutze --force zum Überschreiben)".to_string(),
            });
        }
        if let Some(parent) = cfg_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut cfg = Self {
            language,
            ..Self::default()
        };
        for profile in cfg.profiles.values_mut() {
            profile.preset = preset;
        }
        let json = serde_json::to_string_pretty(&cfg)?;
        fs::write(&cfg_path, format!("{json}\n"))?;
        Ok(cfg_path)
    }

    pub fn profile(&self, name: Option<&str>) -> Result<(&str, &ProfileConfig), MacflyError> {
        let target = name.unwrap_or(&self.default_profile);
        self.profiles
            .get_key_value(target)
            .map(|(k, p)| (k.as_str(), p))
            .ok_or_else(|| MacflyError::ConfigError {
                path: Self::default_path().display().to_string(),
                detail: format!("Unbekanntes Profil '{target}'"),
            })
    }
}

impl NotesScopeConfig {
    pub fn is_account_allowed(&self, account: &str) -> bool {
        if self.allow_accounts.is_empty() {
            return true;
        }
        self.allow_accounts.iter().any(|a| same_name(a, account))
    }

    /// `folder` ist ein Ordnername oder ein ganzer Pfad (`Arbeit/Privat`). Eine Sperre gilt auf
    /// jeder Ebene; `allow_folders` trifft den Ordner selbst, per Name oder per Pfad.
    pub fn is_folder_allowed(&self, folder: &str) -> bool {
        if self.deny_folders.iter().any(|d| is_within(folder, d)) {
            return false;
        }
        let leaf = folder.rsplit('/').next().unwrap_or(folder);
        self.allow_folders.is_empty()
            || self
                .allow_folders
                .iter()
                .any(|a| same_name(a, folder) || same_name(a, leaf))
    }
}

impl MailScopeConfig {
    pub fn is_account_allowed(&self, account: &str) -> bool {
        if self.allow_accounts.is_empty() {
            return true;
        }
        self.allow_accounts.iter().any(|a| same_name(a, account))
    }

    pub fn is_mailbox_allowed(&self, mailbox: &str) -> bool {
        !self.deny_mailboxes.iter().any(|d| is_within(mailbox, d))
    }
}

impl ExportScopeConfig {
    /// Prüft einen Zielordner (`~` wird aufgelöst, `..` ist verboten), erst so, wie er dasteht,
    /// dann den Ort, auf den er über Symlinks wirklich zeigt.
    pub fn check_destination(&self, destination: &str) -> Result<PathBuf, MacflyError> {
        self.check_real_destination(destination, dirs::home_dir().as_deref())
    }

    fn check_real_destination(
        &self,
        destination: &str,
        home: Option<&Path>,
    ) -> Result<PathBuf, MacflyError> {
        let path = self.check_destination_in(destination, home)?;
        let real_scope = Self {
            allow_dirs: self
                .allow_dirs
                .iter()
                .map(|a| {
                    let base = match (a.strip_prefix("~/"), home) {
                        (Some(rest), Some(h)) => h.join(rest),
                        _ => PathBuf::from(a),
                    };
                    resolve_links(&base).display().to_string()
                })
                .collect(),
        };
        let real = resolve_links(&path);
        real_scope.check_destination_in(
            &real.display().to_string(),
            home.map(resolve_links).as_deref(),
        )?;
        Ok(path)
    }

    fn check_destination_in(
        &self,
        destination: &str,
        home: Option<&Path>,
    ) -> Result<PathBuf, MacflyError> {
        let deny = |detail: String| Err(MacflyError::ScopeDenied(detail));
        let raw = destination.trim();
        let path = if let Some(rest) = raw.strip_prefix("~/") {
            match home {
                Some(h) => h.join(rest),
                None => return deny("Home-Ordner nicht ermittelbar".to_string()),
            }
        } else {
            PathBuf::from(raw)
        };
        if !path.is_absolute() {
            return deny(format!("Zielordner '{raw}' muss ein absoluter Pfad sein"));
        }
        if path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return deny(format!("Zielordner '{raw}' darf kein '..' enthalten"));
        }
        if !self.allow_dirs.is_empty() {
            let allowed = self.allow_dirs.iter().any(|a| {
                let base = match a.strip_prefix("~/") {
                    Some(rest) => home.map(|h| h.join(rest)),
                    None => Some(PathBuf::from(a)),
                };
                base.is_some_and(|b| path.starts_with(b))
            });
            if !allowed {
                return deny(format!(
                    "Zielordner '{raw}' liegt außerhalb von `export.allow_dirs`"
                ));
            }
            return Ok(path);
        }
        let Some(home) = home else {
            return deny("Home-Ordner nicht ermittelbar".to_string());
        };
        if !path.starts_with(home) {
            return deny(format!(
                "Zielordner '{raw}' liegt außerhalb des Home-Ordners (erlaube ihn in `export.allow_dirs`)"
            ));
        }
        // Das Dateisystem unterscheidet meist keine Groß-/Kleinschreibung: `~/library` ist `~/Library`.
        let in_library = path
            .strip_prefix(home)
            .ok()
            .and_then(|rest| rest.components().next())
            .is_some_and(|c| fold(&c.as_os_str().to_string_lossy()) == "library");
        if in_library {
            return deny(format!("Zielordner '{raw}' liegt in ~/Library"));
        }
        Ok(path)
    }
}

/// Löst Symlinks auf, soweit der Pfad schon existiert; der Rest bleibt, wie er ist.
pub fn resolve_links(path: &Path) -> PathBuf {
    for base in path.ancestors() {
        if let Ok(real) = fs::canonicalize(base) {
            return match path.strip_prefix(base) {
                Ok(rest) if !rest.as_os_str().is_empty() => real.join(rest),
                _ => real,
            };
        }
    }
    path.to_path_buf()
}

pub fn data_dir() -> PathBuf {
    if let Ok(env_dir) = std::env::var("MACFLY_DATA_DIR") {
        return PathBuf::from(env_dir);
    }
    if let Some(home) = dirs::home_dir() {
        return home.join(".local").join("share").join("macfly");
    }
    PathBuf::from(".macfly-data")
}

fn default_schema_version() -> String {
    "1.0".to_string()
}

fn default_profile_name() -> String {
    "default".to_string()
}

fn default_timeout_secs() -> u64 {
    45
}

fn default_true() -> bool {
    true
}

fn default_max_body_chars() -> usize {
    12_000
}

fn default_deny_folders() -> Vec<String> {
    vec![
        "Passwörter".to_string(),
        "Passwords".to_string(),
        "Zuletzt gelöscht".to_string(),
        "Recently Deleted".to_string(),
    ]
}

fn default_dlp_rules() -> Vec<String> {
    vec![
        "private_key".to_string(),
        "api_key".to_string(),
        "iban".to_string(),
        "credit_card".to_string(),
        "otp_code".to_string(),
        "password".to_string(),
    ]
}

fn default_profiles() -> BTreeMap<String, ProfileConfig> {
    let mut map = BTreeMap::new();
    map.insert("default".to_string(), ProfileConfig::default());
    map
}

#[cfg(test)]
mod export_scope_tests {
    use super::*;

    fn home() -> PathBuf {
        PathBuf::from("/Users/test")
    }

    #[test]
    fn default_scope_allows_home_but_not_library_or_outside() {
        let scope = ExportScopeConfig::default();
        let h = home();
        assert!(
            scope
                .check_destination_in("~/Pictures/Export", Some(&h))
                .is_ok()
        );
        assert!(
            scope
                .check_destination_in("/Users/test/Desktop/x", Some(&h))
                .is_ok()
        );
        assert!(
            scope
                .check_destination_in("~/Library/Preferences", Some(&h))
                .is_err()
        );
        assert!(
            scope
                .check_destination_in("/Volumes/Backup/x", Some(&h))
                .is_err()
        );
        assert!(scope.check_destination_in("/tmp/x", Some(&h)).is_err());
    }

    #[test]
    fn library_is_blocked_in_any_case_and_behind_symlinks() {
        let scope = ExportScopeConfig::default();
        assert!(
            scope
                .check_destination_in("~/library/x", Some(&home()))
                .is_err()
        );
        let h = std::env::temp_dir().join(format!("macfly-home-{}", std::process::id()));
        let _ = fs::remove_dir_all(&h);
        fs::create_dir_all(h.join("Library/Mail")).unwrap();
        fs::create_dir_all(h.join("Pictures")).unwrap();
        std::os::unix::fs::symlink(h.join("Library/Mail"), h.join("Link")).unwrap();
        let check =
            |scope: &ExportScopeConfig, p: &str| scope.check_real_destination(p, Some(&h)).is_ok();
        assert!(check(&scope, "~/Pictures/new/x"));
        assert!(!check(&scope, "~/Link/x"));
        let allow = ExportScopeConfig {
            allow_dirs: vec!["~/Link".to_string()],
        };
        assert!(check(&allow, "~/Link/x"));
        assert!(!check(&allow, "~/Pictures/x"));
        let _ = fs::remove_dir_all(&h);
    }

    #[test]
    fn rejects_relative_and_parent_paths() {
        let scope = ExportScopeConfig::default();
        let h = home();
        assert!(scope.check_destination_in("Pictures/x", Some(&h)).is_err());
        assert!(
            scope
                .check_destination_in("~/Pictures/../Library/x", Some(&h))
                .is_err()
        );
    }

    #[test]
    fn hygiene_allows_only_below_roots() {
        let scope = HygieneScopeConfig::default();
        let h = home();
        assert!(scope.check_path_in("~/Downloads/old.zip", Some(&h)).is_ok());
        assert!(scope.check_path_in("~/Downloads", Some(&h)).is_err());
        assert!(scope.check_path_in("~/Documents/x", Some(&h)).is_err());
        assert!(
            scope
                .check_path_in("~/Downloads/../Documents/x", Some(&h))
                .is_err()
        );
        assert!(scope.check_path_in("Downloads/x", Some(&h)).is_err());
    }

    #[test]
    fn allowlist_replaces_home_rule() {
        let scope = ExportScopeConfig {
            allow_dirs: vec![
                "/Volumes/Backup".to_string(),
                "~/Pictures/Export".to_string(),
            ],
        };
        let h = home();
        assert!(
            scope
                .check_destination_in("/Volumes/Backup/2026", Some(&h))
                .is_ok()
        );
        assert!(
            scope
                .check_destination_in("~/Pictures/Export/a", Some(&h))
                .is_ok()
        );
        assert!(scope.check_destination_in("~/Desktop", Some(&h)).is_err());
    }
}

#[cfg(test)]
mod mail_pacing_tests {
    use super::*;

    #[test]
    fn pacing_is_optional_and_fills_missing_values() {
        let scope: MailScopeConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(scope.pacing, MailPacingConfig::default());
        let scope: MailScopeConfig =
            serde_json::from_str(r#"{"pacing":{"max_load_per_core":1.5}}"#).unwrap();
        assert_eq!(scope.pacing.max_load_per_core, 1.5);
        assert!(scope.pacing.enabled);
        assert_eq!(scope.pacing.max_wait_secs, 1800);
        assert_eq!(scope.pacing.pause_between_blocks_secs, 2);
    }
}

#[cfg(test)]
mod scope_tests {
    use super::*;

    #[test]
    fn a_profile_without_notes_block_keeps_the_default_protection() {
        for raw in [r#"{"preset":"balanced"}"#, r#"{"notes":{}}"#] {
            let p: ProfileConfig = serde_json::from_str(raw).unwrap();
            assert!(!p.notes.is_folder_allowed("Passwörter"), "{raw}");
            assert!(p.notes.skip_password_protected, "{raw}");
        }
    }

    #[test]
    fn denied_folders_cover_subfolders_and_decomposed_names() {
        let notes = NotesScopeConfig {
            deny_folders: vec!["Privat".to_string(), "Verträge".to_string()],
            ..Default::default()
        };
        assert!(!notes.is_folder_allowed("Arbeit/Privat"));
        assert!(!notes.is_folder_allowed("privat/Alt"));
        assert!(!notes.is_folder_allowed("Vertra\u{308}ge"));
        assert!(notes.is_folder_allowed("Privatkunden"));
        let mail = MailScopeConfig {
            deny_mailboxes: vec!["Verträge".to_string()],
            ..Default::default()
        };
        assert!(!mail.is_mailbox_allowed("Vertra\u{308}ge"));
        assert!(!mail.is_mailbox_allowed("Verträge/2026"));
        assert!(mail.is_mailbox_allowed("INBOX"));
    }

    #[test]
    fn allowed_folders_match_by_name_or_path() {
        let notes = NotesScopeConfig {
            allow_folders: vec!["Projekte".to_string(), "Arbeit/Notizen".to_string()],
            ..Default::default()
        };
        assert!(notes.is_folder_allowed("Kunden/Projekte"));
        assert!(notes.is_folder_allowed("Arbeit/Notizen"));
        assert!(!notes.is_folder_allowed("Notizen"));
        assert!(!notes.is_folder_allowed("Projekte/Alt"));
    }
}
