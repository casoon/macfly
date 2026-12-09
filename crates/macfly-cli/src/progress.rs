//! Schrittanzeige auf stderr für lange Mail-Läufe (Scan und Verschieben).
//!
//! Auf einem Terminal ein Schritt mit Spinner, sonst (Pipe, Log, `--format json|agent`)
//! zwei Zeilen je Schritt. stdout bleibt unberührt, JSON-Ausgaben bleiben sauber.

use std::io::IsTerminal;

use macfly_adapters::mail::MailProgress;
use macfly_adapters::pacing::PacingEvent;
use macfly_core::plan_text::Lang;
use runemark::{ColorMode, Console, ProgressMode, TaskSink, TerminalTasks, Tone, Verdict};

pub struct CliProgress {
    sink: TerminalTasks,
    lang: Lang,
}

impl CliProgress {
    /// Beginnt einen Schritt namens `label`.
    pub fn start(color: ColorMode, pretty: bool, label: &str) -> Self {
        // Nicht-pretty-Formate bekommen nie einen Spinner, nur Zeilen auf stderr.
        let is_terminal = pretty && std::io::stderr().is_terminal();
        let sink = TerminalTasks::stderr(ProgressMode::Auto, Console::stderr(color), is_terminal);
        sink.begin(label);
        Self {
            sink,
            lang: Lang::detect(),
        }
    }

    pub fn event(&self, event: &MailProgress) {
        match event {
            // Auf einem Terminal zeigt der Schritt den Lauf; in Logs sind Blöcke nützliche Zeilen.
            MailProgress::Scanning { account, mailbox } if !self.sink.is_interactive() => {
                self.sink.notice(
                    Tone::Info,
                    &self.lang.t(
                        &format!("lese {account} / {mailbox}"),
                        &format!("reading {account} / {mailbox}"),
                    ),
                );
            }
            MailProgress::Moved {
                block,
                blocks,
                moved,
                total,
            } if !self.sink.is_interactive() => {
                self.sink.notice(
                    Tone::Info,
                    &self.lang.t(
                        &format!("Block {block}/{blocks}, {moved}/{total} Mails verschoben"),
                        &format!("block {block}/{blocks}, {moved}/{total} mails moved"),
                    ),
                );
            }
            MailProgress::Pacing(PacingEvent::Paused { reading, .. }) => {
                self.sink.notice(
                    Tone::Warning,
                    &self.lang.t(
                        &format!(
                            "pausiert: Mac ausgelastet (Last {:.1} auf {} Kernen, Mail antwortet in {:.1} s)",
                            reading.load, reading.cores, reading.probe_secs
                        ),
                        &format!("paused: Mac busy ({reading})"),
                    ),
                );
            }
            MailProgress::Pacing(PacingEvent::Resumed { waited_secs }) => {
                self.sink.notice(
                    Tone::Info,
                    &self.lang.t(
                        &format!("weiter nach {waited_secs} s Pause"),
                        &format!("resumed after {waited_secs} s"),
                    ),
                );
            }
            MailProgress::Scanning { .. } | MailProgress::Moved { .. } => {}
        }
    }

    /// Schließt den Schritt; `detail` steht in Klammern hinter dem Namen.
    pub fn finish(&self, verdict: Verdict, detail: &str) {
        self.sink.finish(verdict, detail);
    }
}
