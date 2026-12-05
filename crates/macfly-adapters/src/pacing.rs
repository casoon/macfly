//! Lastabhängiges Tempo für Apple Mail: Auf großen Postfächern antwortet Mail (IMAP-Sync,
//! AppleEvents laufen einzeln hintereinander) bei ausgelastetem Mac so langsam, dass Aufrufe in
//! Timeouts laufen. Vor jedem Scan und jedem Verschiebe-Block wird deshalb gewartet, bis der Mac
//! und Mail wieder ansprechbar sind.

use std::fmt;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use macfly_core::config::MailPacingConfig;
use macfly_core::error::MacflyError;

use crate::jxa::run_jxa;

const SCRIPT_PROBE: &str = r#"
ObjC.import("Foundation");
(function () {
  $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
  return JSON.stringify({ accounts: Application("Mail").accounts().length });
})();
"#;

/// Obergrenze für die Antwortzeit-Messung; ein Timeout zählt als "Mail ausgelastet".
const PROBE_TIMEOUT_SECS: u64 = 60;
/// Abstand zwischen zwei Messungen, solange gewartet wird.
const POLL_SECS: u64 = 30;

#[derive(Debug, Clone, PartialEq)]
pub struct Pacing {
    pub enabled: bool,
    pub max_load_per_core: f64,
    pub max_probe_secs: f64,
    pub max_wait_secs: u64,
    pub pause_between_blocks_secs: u64,
    pub poll_secs: u64,
}

impl From<&MailPacingConfig> for Pacing {
    fn from(c: &MailPacingConfig) -> Self {
        Self {
            enabled: c.enabled,
            max_load_per_core: c.max_load_per_core,
            max_probe_secs: c.max_probe_secs,
            max_wait_secs: c.max_wait_secs,
            pause_between_blocks_secs: c.pause_between_blocks_secs,
            poll_secs: POLL_SECS,
        }
    }
}

/// Eine Messung: Systemlast und Antwortzeit von Mail.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    /// 1-Minuten-Lastdurchschnitt.
    pub load: f64,
    pub cores: usize,
    pub probe_secs: f64,
}

impl Reading {
    pub fn load_per_core(&self) -> f64 {
        self.load / self.cores.max(1) as f64
    }
}

impl fmt::Display for Reading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "load {:.1} on {} cores, Mail answers in {:.1} s",
            self.load, self.cores, self.probe_secs
        )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PacingEvent {
    /// Der Mac oder Mail ist ausgelastet; der Lauf wartet.
    Paused { reading: Reading, waited_secs: u64 },
    /// Es ist wieder ruhig genug, der Lauf geht weiter.
    Resumed { waited_secs: u64 },
}

impl fmt::Display for PacingEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Paused { reading, .. } => write!(f, "paused: Mac busy ({reading})"),
            Self::Resumed { waited_secs } => write!(f, "resumed after {waited_secs} s"),
        }
    }
}

/// Ergebnis von [`wait_until_calm`]; "zu beschäftigt" ist kein Fehler.
#[derive(Debug, Clone, PartialEq)]
pub enum Calm {
    Ready,
    TooBusy { reading: Reading, waited_secs: u64 },
}

impl Calm {
    /// `Ok(())` wenn weitergearbeitet werden darf, sonst `MacflyError::MailBusy`.
    pub fn or_busy(self) -> Result<(), MacflyError> {
        match self {
            Self::Ready => Ok(()),
            Self::TooBusy {
                reading,
                waited_secs,
            } => Err(MacflyError::MailBusy(format!(
                "gave up after {waited_secs} s ({reading})"
            ))),
        }
    }
}

pub fn is_busy(p: &Pacing, r: &Reading) -> bool {
    r.load_per_core() > p.max_load_per_core || r.probe_secs > p.max_probe_secs
}

/// Pause nach einem Block: mindestens die konfigurierte, bei langsamen Blöcken die halbe Blockdauer.
pub fn block_pause(p: &Pacing, last_block: Duration) -> Duration {
    if !p.enabled {
        return Duration::ZERO;
    }
    Duration::from_secs(p.pause_between_blocks_secs).max(last_block / 2)
}

/// Quelle der Messwerte und des Schlafens; in Tests ersetzbar.
pub trait Meter {
    fn read(&self) -> Reading;
    fn sleep(&self, secs: u64);
}

pub struct SystemMeter;

impl Meter for SystemMeter {
    fn read(&self) -> Reading {
        let load = sysctl("vm.loadavg")
            .and_then(|s| parse_loadavg(&s))
            .unwrap_or(0.0);
        let cores = sysctl("hw.ncpu")
            .and_then(|s| s.trim().parse().ok())
            .unwrap_or(1);
        Reading {
            load,
            cores,
            probe_secs: probe_mail(),
        }
    }

    fn sleep(&self, secs: u64) {
        thread::sleep(Duration::from_secs(secs));
    }
}

fn sysctl(key: &str) -> Option<String> {
    let out = Command::new("sysctl").args(["-n", key]).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// `{ 9.24 23.51 40.36 }` → 9.24 (1-Minuten-Wert).
fn parse_loadavg(s: &str) -> Option<f64> {
    s.trim_matches(|c: char| c == '{' || c == '}' || c.is_whitespace())
        .split_whitespace()
        .next()?
        .replace(',', ".")
        .parse()
        .ok()
}

/// Dauer einer billigen JXA-Anfrage an Mail; ein Timeout zählt als Obergrenze, andere Fehler
/// (z. B. fehlende Berechtigung) als 0, damit sie beim eigentlichen Aufruf gemeldet werden.
fn probe_mail() -> f64 {
    let start = Instant::now();
    match run_jxa::<_, serde_json::Value>(
        "Apple Mail",
        SCRIPT_PROBE,
        &serde_json::json!({}),
        PROBE_TIMEOUT_SECS,
    ) {
        Err(MacflyError::Timeout { seconds }) => seconds as f64,
        Err(_) => 0.0,
        Ok(_) => start.elapsed().as_secs_f64(),
    }
}

/// Wartet, bis Mac und Mail ruhig genug sind (misst echt: `sysctl` und eine Mail-Anfrage).
pub fn wait_until_calm(p: &Pacing, on_event: &dyn Fn(PacingEvent)) -> Calm {
    wait_until_calm_with(&SystemMeter, p, on_event)
}

pub fn wait_until_calm_with(m: &dyn Meter, p: &Pacing, on_event: &dyn Fn(PacingEvent)) -> Calm {
    if !p.enabled {
        return Calm::Ready;
    }
    let mut waited = 0u64;
    let mut paused = false;
    loop {
        let reading = m.read();
        if !is_busy(p, &reading) {
            if paused {
                on_event(PacingEvent::Resumed {
                    waited_secs: waited,
                });
            }
            return Calm::Ready;
        }
        if waited >= p.max_wait_secs {
            return Calm::TooBusy {
                reading,
                waited_secs: waited,
            };
        }
        paused = true;
        on_event(PacingEvent::Paused {
            reading,
            waited_secs: waited,
        });
        m.sleep(p.poll_secs);
        waited += p.poll_secs;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    struct Scripted {
        readings: RefCell<Vec<Reading>>,
        slept: Cell<u64>,
    }

    impl Meter for Scripted {
        fn read(&self) -> Reading {
            let mut r = self.readings.borrow_mut();
            if r.len() > 1 { r.remove(0) } else { r[0] }
        }
        fn sleep(&self, secs: u64) {
            self.slept.set(self.slept.get() + secs);
        }
    }

    fn reading(load: f64, probe: f64) -> Reading {
        Reading {
            load,
            cores: 10,
            probe_secs: probe,
        }
    }

    fn pacing() -> Pacing {
        Pacing::from(&MailPacingConfig::default())
    }

    fn run(readings: Vec<Reading>, p: &Pacing) -> (Calm, Vec<PacingEvent>, u64) {
        let m = Scripted {
            readings: RefCell::new(readings),
            slept: Cell::new(0),
        };
        let events = RefCell::new(Vec::new());
        let calm = wait_until_calm_with(&m, p, &|e| events.borrow_mut().push(e));
        (calm, events.into_inner(), m.slept.get())
    }

    #[test]
    fn calm_system_passes_without_events() {
        let (calm, events, slept) = run(vec![reading(5.0, 0.4)], &pacing());
        assert_eq!(calm, Calm::Ready);
        assert!(events.is_empty());
        assert_eq!(slept, 0);
    }

    #[test]
    fn busy_thresholds_are_per_core_load_and_probe_latency() {
        let p = pacing();
        assert!(!is_busy(&p, &reading(20.0, 5.0)));
        assert!(is_busy(&p, &reading(20.1, 0.1)));
        assert!(is_busy(&p, &reading(1.0, 5.1)));
    }

    #[test]
    fn pauses_until_calm_and_then_resumes() {
        let (calm, events, slept) = run(
            vec![reading(40.0, 0.5), reading(30.0, 8.0), reading(3.0, 0.5)],
            &pacing(),
        );
        assert_eq!(calm, Calm::Ready);
        assert_eq!(slept, 60);
        assert_eq!(events.len(), 3);
        assert!(matches!(
            events[0],
            PacingEvent::Paused { waited_secs: 0, .. }
        ));
        assert!(matches!(
            events[1],
            PacingEvent::Paused {
                waited_secs: 30,
                ..
            }
        ));
        assert_eq!(events[2], PacingEvent::Resumed { waited_secs: 60 });
        assert_eq!(
            events[0].to_string(),
            "paused: Mac busy (load 40.0 on 10 cores, Mail answers in 0.5 s)"
        );
    }

    #[test]
    fn gives_up_after_max_wait_without_an_error() {
        let p = Pacing {
            max_wait_secs: 90,
            ..pacing()
        };
        let (calm, events, slept) = run(vec![reading(50.0, 9.0)], &p);
        assert_eq!(slept, 90);
        assert_eq!(events.len(), 3);
        match calm {
            Calm::TooBusy { waited_secs, .. } => assert_eq!(waited_secs, 90),
            Calm::Ready => panic!("must give up"),
        }
        assert!(matches!(
            Calm::TooBusy {
                reading: reading(50.0, 9.0),
                waited_secs: 90
            }
            .or_busy(),
            Err(MacflyError::MailBusy(_))
        ));
    }

    #[test]
    fn disabled_pacing_never_measures_or_waits() {
        let p = Pacing {
            enabled: false,
            ..pacing()
        };
        let (calm, events, slept) = run(vec![reading(99.0, 99.0)], &p);
        assert_eq!(calm, Calm::Ready);
        assert!(events.is_empty());
        assert_eq!(slept, 0);
        assert_eq!(block_pause(&p, Duration::from_secs(40)), Duration::ZERO);
    }

    #[test]
    fn block_pause_scales_with_the_last_block() {
        let p = pacing();
        assert_eq!(
            block_pause(&p, Duration::from_secs(1)),
            Duration::from_secs(2)
        );
        assert_eq!(
            block_pause(&p, Duration::from_secs(30)),
            Duration::from_secs(15)
        );
    }

    #[test]
    fn parses_sysctl_loadavg() {
        assert_eq!(parse_loadavg("{ 9.24 23.51 40.36 }"), Some(9.24));
        assert_eq!(parse_loadavg("{ 1,50 2,00 3,00 }"), Some(1.5));
        assert_eq!(parse_loadavg("kaputt"), None);
    }
}
