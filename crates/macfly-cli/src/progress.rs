//! Fortschrittsanzeige auf stderr für lange Mail-Läufe (Scan und Verschiebe-Blöcke).
//!
//! Auf einem Terminal ein Balken mit Statuszeile, sonst (Pipe, Log, `--format json|agent`)
//! einfache Zeilen. stdout bleibt unberührt, JSON-Ausgaben bleiben sauber.

use std::cell::Cell;
use std::io::IsTerminal;

use macfly_adapters::mail::MailProgress;
use macfly_adapters::pacing::PacingEvent;
use macfly_core::plan_text::Lang;
use runemark::{ColorMode, Console, ProgressMode, ProgressSink, TerminalProgress, Tone, Verdict};

pub struct CliProgress {
    sink: TerminalProgress,
    lang: Lang,
    position: Cell<u64>,
    scans: Cell<u64>,
}

impl CliProgress {
    /// Startet eine Anzeige mit `total` Arbeitseinheiten (Postfach-Scans oder zu verschiebende Mails).
    pub fn start(color: ColorMode, pretty: bool, total: u64, message: &str) -> Self {
        // Nicht-pretty-Formate bekommen nie einen Balken, nur Zeilen auf stderr.
        let is_terminal = pretty && std::io::stderr().is_terminal();
        let sink =
            TerminalProgress::stderr(ProgressMode::Auto, Console::stderr(color), is_terminal);
        sink.start(total, message);
        Self {
            sink,
            lang: Lang::detect(),
            position: Cell::new(0),
            scans: Cell::new(0),
        }
    }

    fn status(&self, position: Option<u64>, tone: Tone, text: &str) {
        if let Some(p) = position {
            self.position.set(p);
        }
        self.sink.advance(self.position.get(), text);
        if !self.sink.is_interactive() {
            self.sink.notice(tone, text);
        }
    }

    pub fn event(&self, event: &MailProgress) {
        match event {
            MailProgress::Scanning { account, mailbox } => {
                let text = self.lang.t(
                    &format!("arbeite: lese {account} / {mailbox}"),
                    &format!("working: reading {account} / {mailbox}"),
                );
                // Jeder Scan zählt als eine Einheit; der Balken rückt beim Start des nächsten vor.
                let scans = self.scans.get();
                self.scans.set(scans + 1);
                self.status(Some(scans), Tone::Info, &text);
            }
            MailProgress::Moved {
                block,
                blocks,
                moved,
                total,
            } => {
                let text = self.lang.t(
                    &format!("arbeite: Block {block}/{blocks}, {moved}/{total} Mails verschoben"),
                    &format!("working: block {block}/{blocks}, {moved}/{total} mails moved"),
                );
                self.status(Some(*moved as u64), Tone::Info, &text);
            }
            MailProgress::Pacing(PacingEvent::Paused { reading, .. }) => {
                let text = self.lang.t(
                    &format!(
                        "pausiert: Mac ausgelastet (Last {:.1} auf {} Kernen, Mail antwortet in {:.1} s)",
                        reading.load, reading.cores, reading.probe_secs
                    ),
                    &format!("paused: Mac busy ({reading})"),
                );
                self.status(None, Tone::Warning, &text);
            }
            MailProgress::Pacing(PacingEvent::Resumed { waited_secs }) => {
                let text = self.lang.t(
                    &format!("arbeite: weiter nach {waited_secs} s Pause"),
                    &format!("working: resumed after {waited_secs} s"),
                );
                self.status(None, Tone::Info, &text);
            }
        }
    }

    pub fn finish(&self, verdict: Verdict, message: &str) {
        self.sink.finish(verdict, message);
    }
}
