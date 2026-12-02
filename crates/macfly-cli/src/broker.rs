//! `macfly broker`: ein Prozess mit den macOS-Automation-Rechten bedient Befehle von Clients
//! über einen privaten Unix-Socket, damit KI-Agenten selbst keine Rechte brauchen.
//!
//! Der Broker führt nur erlaubte Befehle aus (siehe `check_args`), nie Freigaben
//! (`plan approve`), Konfiguration oder Zeitpläne, und er legt Profil und Config selbst fest.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use macfly_core::config::{Config, ProfileConfig, data_dir};
use macfly_core::error::MacflyError;
use serde::{Deserialize, Serialize};

const MAX_REQUEST_BYTES: u64 = 4 * 1024 * 1024;
const COMMAND_TIMEOUT: Duration = Duration::from_secs(600);

/// Befehle, die der Broker ausführt. Alles andere (config, skill, schedule, mcp, broker, agent)
/// bleibt dem Nutzer im Terminal vorbehalten.
const ALLOWED: &[&str] = &[
    "doctor",
    "notes",
    "mail",
    "calendar",
    "reminders",
    "music",
    "hygiene",
    "index",
    "shortcuts",
    "contacts",
    "safari",
    "photos",
    "context",
    "report",
    "policy",
    "history",
    "plan",
];
/// `plan approve` ist absichtlich nicht dabei: Freigaben gibt nur ein Mensch im Terminal.
const ALLOWED_PLAN: &[&str] = &["create", "list", "inspect", "apply"];
/// Flags, mit denen ein Client Profil, Config oder Schwärzung selbst bestimmen könnte.
const FORBIDDEN_FLAGS: &[&str] = &["--profile", "--config", "--no-redact", "--broker"];

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    /// CLI-Argumente (Befehlsmodus).
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub stdin: Option<String>,
    /// MCP-Werkzeug (Werkzeugmodus): Name und Argumente; `args` bleibt dann leer.
    #[serde(default)]
    pub tool: Option<String>,
    #[serde(default)]
    pub arguments: Option<serde_json::Value>,
}

/// Profil, Config und Einstellungen, die der Broker für Werkzeug-Aufrufe im Speicher hält.
struct ToolContext {
    cfg: Config,
    profile_name: String,
    profile: ProfileConfig,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Response {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

pub fn default_socket() -> PathBuf {
    data_dir().join("broker.sock")
}

/// Socket aus `MACFLY_BROKER` (Pfad, `1` = Standardpfad, `0`/leer = aus) oder dem Flag `--broker`.
pub fn client_socket(args: &[String]) -> Option<PathBuf> {
    let flag = args.iter().any(|a| a == "--broker");
    match std::env::var("MACFLY_BROKER").ok().as_deref() {
        Some("") | Some("0") => flag.then(default_socket),
        Some("1") => Some(default_socket()),
        Some(path) => Some(PathBuf::from(path)),
        None => flag.then(default_socket),
    }
}

/// Prüft die Argumente eines Clients; Fehler nennt den Grund.
pub fn check_args(args: &[String]) -> Result<(), String> {
    let mut positional = Vec::new();
    let mut skip = false;
    for a in args {
        if skip {
            skip = false;
            continue;
        }
        let name = a.split('=').next().unwrap_or(a);
        if FORBIDDEN_FLAGS.contains(&name) {
            return Err(format!("Flag '{name}' ist über den Broker nicht erlaubt"));
        }
        if a == "--format" || a == "--color" {
            skip = true;
            continue;
        }
        if a.starts_with('-') {
            continue;
        }
        positional.push(a.as_str());
    }
    let Some(command) = positional.first() else {
        return Err("kein Befehl angegeben".to_string());
    };
    if !ALLOWED.contains(command) {
        return Err(format!(
            "Befehl '{command}' läuft nicht über den Broker (nur im Terminal)"
        ));
    }
    if *command == "plan" {
        match positional.get(1) {
            Some(sub) if ALLOWED_PLAN.contains(sub) => {}
            Some(sub) => {
                return Err(format!(
                    "`plan {sub}` läuft nicht über den Broker (Freigaben nur im Terminal)"
                ));
            }
            None => return Err("`plan` braucht einen Unterbefehl".to_string()),
        }
    }
    Ok(())
}

fn run_command(req: &Request, pinned: &[String], exe: &Path) -> Result<Response, MacflyError> {
    let mut child = Command::new(exe)
        .args(pinned)
        .args(&req.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_remove("MACFLY_BROKER")
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        if let Some(data) = &req.stdin {
            let _ = stdin.write_all(data.as_bytes());
        }
    }
    let mut out = child.stdout.take().expect("stdout");
    let mut err = child.stderr.take().expect("stderr");
    let out_h = thread::spawn(move || {
        let mut s = String::new();
        let _ = out.read_to_string(&mut s);
        s
    });
    let err_h = thread::spawn(move || {
        let mut s = String::new();
        let _ = err.read_to_string(&mut s);
        s
    });
    let deadline = Instant::now() + COMMAND_TIMEOUT;
    let code = loop {
        if let Some(status) = child.try_wait()? {
            break status.code().unwrap_or(1);
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break 124;
        }
        thread::sleep(Duration::from_millis(25));
    };
    Ok(Response {
        exit_code: code,
        stdout: out_h.join().unwrap_or_default(),
        stderr: err_h.join().unwrap_or_default(),
    })
}

/// Führt ein MCP-Werkzeug im Broker aus. Es sind genau die Werkzeuge des MCP-Servers
/// (nur Lesen, Kontext und Pläne; keine Freigabe).
fn run_tool(ctx: &ToolContext, name: &str, args: &serde_json::Value) -> Response {
    match crate::mcp::dispatch_tool(&ctx.cfg, &ctx.profile_name, &ctx.profile, name, args) {
        Ok(v) => Response {
            exit_code: 0,
            stdout: v.to_string(),
            stderr: String::new(),
        },
        Err(e) => Response {
            exit_code: 1,
            stdout: e.to_envelope_value().to_string(),
            stderr: String::new(),
        },
    }
}

fn handle(stream: UnixStream, pinned: &[String], exe: &Path, ctx: &ToolContext) {
    let mut line = String::new();
    let mut reader = BufReader::new((&stream).take(MAX_REQUEST_BYTES));
    let resp = match reader.read_line(&mut line) {
        Ok(_) => match serde_json::from_str::<Request>(&line) {
            Ok(req) if req.tool.is_some() => run_tool(
                ctx,
                req.tool.as_deref().unwrap_or(""),
                &req.arguments
                    .clone()
                    .unwrap_or_else(|| serde_json::json!({})),
            ),
            Ok(req) => match check_args(&req.args) {
                Ok(()) => run_command(&req, pinned, exe).unwrap_or_else(|e| Response {
                    exit_code: 1,
                    stdout: String::new(),
                    stderr: e.to_string(),
                }),
                Err(msg) => Response {
                    exit_code: 126,
                    stdout: String::new(),
                    stderr: format!("Broker: {msg}\n"),
                },
            },
            Err(e) => Response {
                exit_code: 1,
                stdout: String::new(),
                stderr: format!("Broker: ungültige Anfrage: {e}\n"),
            },
        },
        Err(e) => Response {
            exit_code: 1,
            stdout: String::new(),
            stderr: format!("Broker: {e}\n"),
        },
    };
    let mut w = &stream;
    if let Ok(json) = serde_json::to_string(&resp) {
        let _ = writeln!(w, "{json}");
    }
}

/// Startet den Broker und blockiert. `profile`/`config` werden allen Befehlen vorangestellt.
pub fn serve(
    socket: &Path,
    profile: Option<&str>,
    config: Option<&Path>,
) -> Result<(), MacflyError> {
    if let Some(dir) = socket.parent() {
        // Rechte nur an einem Ordner ändern, den der Broker selbst anlegt.
        if !dir.exists() {
            std::fs::create_dir_all(dir)?;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
    }
    if socket.exists() {
        if UnixStream::connect(socket).is_ok() {
            return Err(MacflyError::PlanError(format!(
                "Auf {} läuft bereits ein Broker",
                socket.display()
            )));
        }
        std::fs::remove_file(socket)?;
    }
    let listener = UnixListener::bind(socket)?;
    std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600))?;

    let mut pinned: Vec<String> = Vec::new();
    if let Some(p) = profile {
        pinned.extend(["--profile".to_string(), p.to_string()]);
    }
    if let Some(c) = config {
        pinned.extend(["--config".to_string(), c.display().to_string()]);
    }
    let exe = std::env::current_exe()?;
    let (cfg, _, _) = Config::load_or_default(config)?;
    let (tool_profile_name, tool_profile) = {
        let (n, p) = cfg.profile(profile)?;
        (n.to_string(), p.clone())
    };
    let ctx = std::sync::Arc::new(ToolContext {
        cfg,
        profile_name: tool_profile_name,
        profile: tool_profile,
    });
    eprintln!(
        "macfly-broker lauscht auf {} (Profil: {}). Beenden mit Ctrl-C.",
        socket.display(),
        profile.unwrap_or("Standard")
    );
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let pinned = pinned.clone();
        let exe = exe.clone();
        let ctx = ctx.clone();
        thread::spawn(move || handle(stream, &pinned, &exe, &ctx));
    }
    Ok(())
}

/// Schickt die Argumente an den Broker und gibt dessen Antwort zurück.
pub fn request(
    socket: &Path,
    args: Vec<String>,
    stdin: Option<String>,
) -> Result<Response, MacflyError> {
    let mut stream = UnixStream::connect(socket).map_err(|e| {
        MacflyError::ScriptError(format!(
            "Broker unter {} nicht erreichbar ({e}). Starten mit: macfly broker serve",
            socket.display()
        ))
    })?;
    let line = serde_json::to_string(&Request {
        args,
        stdin,
        tool: None,
        arguments: None,
    })?;
    writeln!(stream, "{line}")?;
    let mut resp = String::new();
    BufReader::new(&stream).read_line(&mut resp)?;
    serde_json::from_str(&resp).map_err(MacflyError::from)
}

/// Ruft ein MCP-Werkzeug über den Broker auf. `Err` ist der Fehler-Umschlag (JSON), wie ihn der
/// MCP-Server selbst liefern würde, auch bei Verbindungsfehlern.
pub fn call_tool(
    socket: &Path,
    name: &str,
    arguments: &serde_json::Value,
) -> Result<serde_json::Value, serde_json::Value> {
    let ask = || -> Result<Response, MacflyError> {
        let mut stream = UnixStream::connect(socket).map_err(|e| {
            MacflyError::ScriptError(format!(
                "Broker unter {} nicht erreichbar ({e}). Starten mit: macfly broker serve",
                socket.display()
            ))
        })?;
        let line = serde_json::to_string(&Request {
            args: Vec::new(),
            stdin: None,
            tool: Some(name.to_string()),
            arguments: Some(arguments.clone()),
        })?;
        writeln!(stream, "{line}")?;
        let mut raw = String::new();
        BufReader::new(&stream).read_line(&mut raw)?;
        Ok(serde_json::from_str(&raw)?)
    };
    let resp = ask().map_err(|e| e.to_envelope_value())?;
    let body: serde_json::Value =
        serde_json::from_str(&resp.stdout).map_err(|e| MacflyError::from(e).to_envelope_value())?;
    if resp.exit_code == 0 {
        Ok(body)
    } else {
        Err(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn allows_reads_and_plan_lifecycle_but_not_approval() {
        assert!(check_args(&a(&["--format", "agent", "notes", "list"])).is_ok());
        assert!(check_args(&a(&["plan", "create", "--stdin"])).is_ok());
        assert!(check_args(&a(&["plan", "apply", "plan-1"])).is_ok());
        assert!(check_args(&a(&["plan", "approve", "plan-1"])).is_err());
        assert!(check_args(&a(&["plan"])).is_err());
    }

    #[test]
    fn denies_admin_commands_and_profile_override() {
        for cmd in ["config", "skill", "schedule", "mcp", "broker", "agent"] {
            assert!(check_args(&a(&[cmd])).is_err(), "{cmd}");
        }
        assert!(check_args(&a(&["notes", "list", "--profile", "open"])).is_err());
        assert!(check_args(&a(&["notes", "read", "x", "--no-redact"])).is_err());
        assert!(check_args(&a(&["--config=/tmp/x.json", "notes", "list"])).is_err());
        assert!(check_args(&a(&[])).is_err());
    }

    #[test]
    fn tool_calls_round_trip_through_the_broker() {
        let dir = std::env::temp_dir().join(format!("mfb-{}", std::process::id()));
        let socket = dir.join("b.sock");
        let sock = socket.clone();
        std::thread::spawn(move || {
            let _ = serve(&sock, None, None);
        });
        for _ in 0..100 {
            if socket.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        // Unbekanntes Werkzeug: kommt als Fehler-Umschlag zurück, ohne macOS anzufassen.
        let err = call_tool(&socket, "gibt_es_nicht", &serde_json::json!({})).unwrap_err();
        assert_eq!(err["ok"], false);
        // Ohne laufenden Broker: Fehler-Umschlag mit Hinweis, kein Absturz.
        let gone = call_tool(
            &dir.join("nope.sock"),
            "notes_overview",
            &serde_json::json!({}),
        )
        .unwrap_err();
        assert!(
            gone["error"]["message"]
                .as_str()
                .unwrap()
                .contains("Broker")
        );
        let _ = std::fs::remove_dir_all(dir);
    }
}
