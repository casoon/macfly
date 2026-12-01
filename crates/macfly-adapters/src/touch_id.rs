use macfly_core::error::MacflyError;
use serde::{Deserialize, Serialize};

use crate::jxa::run_jxa;

const SCRIPT: &str = include_str!("../scripts/touch_id.js");

#[derive(Serialize)]
struct Request<'a> {
    reason: &'a str,
    allow_password: bool,
}

#[derive(Deserialize)]
struct Response {
    available: bool,
    approved: bool,
}

/// Ergebnis der Touch-ID-Abfrage.
#[derive(Debug, PartialEq, Eq)]
pub enum TouchIdResult {
    Approved,
    Denied,
    /// Kein Touch ID verfügbar (kein Sensor, nicht eingerichtet).
    Unavailable,
}

/// Zeigt den macOS-Dialog mit `reason` und wartet auf die Entscheidung.
/// Mit `allow_password` genügt auch Apple Watch oder das Anmeldepasswort.
pub fn authenticate(
    reason: &str,
    allow_password: bool,
    timeout_secs: u64,
) -> Result<TouchIdResult, MacflyError> {
    let res: Response = run_jxa(
        "Touch ID",
        SCRIPT,
        &Request {
            reason,
            allow_password,
        },
        timeout_secs,
    )?;
    Ok(match (res.available, res.approved) {
        (false, _) => TouchIdResult::Unavailable,
        (true, true) => TouchIdResult::Approved,
        (true, false) => TouchIdResult::Denied,
    })
}
