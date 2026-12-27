use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use crate::config::DlpConfig;

type FindFn = fn(&str) -> Vec<Range<usize>>;

struct Rule {
    name: &'static str,
    label: &'static str,
    regex: Regex,
    /// Sucht im Treffer die Stellen, die wirklich geschwärzt werden (z. B. per Luhn-Prüfsumme).
    /// Ohne Suche gilt der ganze Treffer.
    find: Option<FindFn>,
}

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    vec![
        Rule {
            name: "private_key",
            label: "PRIVATE_KEY",
            regex: Regex::new(
                // Auch PGP-Blöcke; ohne Endzeile (abgeschnittener Text) bis zum Schluss.
                r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----.*?(?:-----END [A-Z0-9 ]*PRIVATE KEY(?: BLOCK)?-----|\z)",
            )
            .expect("valid private_key regex"),
            find: None,
        },
        Rule {
            name: "api_key",
            label: "API_KEY",
            regex: Regex::new(
                r"\b(?:sk-[A-Za-z0-9_-]{20,}|gh[pousr]_[A-Za-z0-9]{20,}|AKIA[0-9A-Z]{16}|AIza[0-9A-Za-z_-]{35}|xox[baprs]-[0-9A-Za-z-]{10,})\b",
            )
            .expect("valid api_key regex"),
            find: None,
        },
        Rule {
            name: "iban",
            label: "IBAN",
            regex: Regex::new(r"\b[A-Z]{2}\d{2}(?:[ ]?[A-Z0-9]{4}){3,7}(?:[ ]?[A-Z0-9]{1,4})?\b")
                .expect("valid iban regex"),
            find: None,
        },
        Rule {
            name: "credit_card",
            label: "CREDIT_CARD",
            // Ziffernfolge ab 13 Stellen, auch in Gruppen; darin sucht `card_numbers` die Karten.
            regex: Regex::new(r"\b\d(?:[ \u{a0}-]?\d){12,}\b").expect("valid credit_card regex"),
            find: Some(card_numbers),
        },
        Rule {
            name: "otp_code",
            label: "OTP_CODE",
            regex: Regex::new(
                r"(?i)\b(?:otp|tan|2fa|verification code|sicherheitscode|bestätigungscode|code)\s*[:#-]?\s*\d{6}\b",
            )
            .expect("valid otp_code regex"),
            find: None,
        },
        Rule {
            // Nur der Wert hinter dem Schlüsselwort wird geschwärzt, das Schlüsselwort bleibt lesbar.
            name: "password",
            label: "PASSWORD",
            regex: Regex::new(
                r"(?i)\b(?:passwort|kennwort|password|passwd|pwd|pin)\s*[:=]\s*(?P<secret>\S+)",
            )
            .expect("valid password regex"),
            find: None,
        },
    ]
});

#[derive(Debug, Clone)]
pub struct RedactionResult {
    pub text: String,
    pub counts: BTreeMap<String, usize>,
    pub truncated: bool,
}

pub fn apply_dlp(input: &str, cfg: &DlpConfig) -> RedactionResult {
    let (mut text, counts) = redact_all(input, cfg);

    let mut truncated = false;
    if cfg.max_body_chars > 0 && text.chars().count() > cfg.max_body_chars {
        text = text.chars().take(cfg.max_body_chars).collect::<String>();
        text.push_str("\n… [gekürzt durch max_body_chars]");
        truncated = true;
    }

    RedactionResult {
        text,
        counts,
        truncated,
    }
}

/// Schwärzt kurze Texte wie Betreffe und Titel, ohne sie zu kürzen.
pub fn redact(input: &str, cfg: &DlpConfig) -> String {
    redact_all(input, cfg).0
}

fn redact_all(input: &str, cfg: &DlpConfig) -> (String, BTreeMap<String, usize>) {
    let mut text = input.to_string();
    let mut counts = BTreeMap::new();
    if !cfg.enabled {
        return (text, counts);
    }
    for rule in RULES.iter() {
        if !cfg.redact.iter().any(|r| r.eq_ignore_ascii_case(rule.name)) {
            continue;
        }
        let mut hit_count = 0usize;
        let mut out = String::with_capacity(text.len());
        let mut copied = 0;
        for caps in rule.regex.captures_iter(&text) {
            let whole = caps.get(0).expect("match");
            let spans = match (rule.find, caps.name("secret")) {
                (Some(find), _) => find(whole.as_str())
                    .into_iter()
                    .map(|r| whole.start() + r.start..whole.start() + r.end)
                    .collect(),
                (None, Some(secret)) => vec![secret.range()],
                (None, None) => vec![whole.range()],
            };
            for span in spans {
                hit_count += 1;
                out.push_str(&text[copied..span.start]);
                out.push_str(&format!("[REDACTED:{}_{hit_count}]", rule.label));
                copied = span.end;
            }
        }
        if hit_count > 0 {
            out.push_str(&text[copied..]);
            text = out;
            counts.insert(rule.name.to_string(), hit_count);
        }
    }
    (text, counts)
}

/// Kartennummern in einer Ziffernfolge. Direkt davor oder dahinter dürfen weitere Zahlen stehen,
/// etwa das Ablaufdatum. Geprüft werden die ganze Folge und jeder Abschnitt aus Gruppen ab vier
/// Ziffern, deren letzte kürzer sein darf (`4111 1111 1111 1111 003`).
fn card_numbers(candidate: &str) -> Vec<Range<usize>> {
    let mut groups: Vec<Range<usize>> = Vec::new();
    for (i, c) in candidate.char_indices() {
        match groups.last_mut() {
            Some(g) if c.is_ascii_digit() && g.end == i => g.end = i + 1,
            _ if c.is_ascii_digit() => groups.push(i..i + 1),
            _ => {}
        }
    }
    let is_card = |part: &[Range<usize>]| {
        let digits: usize = part.iter().map(ExactSizeIterator::len).sum();
        (13..=19).contains(&digits)
            && luhn_valid(&candidate[part[0].start..part[part.len() - 1].end])
    };
    if is_card(&groups) {
        return std::iter::once(0..candidate.len()).collect();
    }
    // Alle Treffer zusammengelegt: Eine zufällig gültige Teilfolge soll keine Ziffern der Karte
    // stehen lassen.
    let mut found: Vec<Range<usize>> = Vec::new();
    for i in 0..groups.len() {
        for end in i + 1..=groups.len() {
            let part = &groups[i..end];
            let long = |g: &Range<usize>| g.len() >= 4;
            if !long(&part[0]) || !part[..part.len() - 1].iter().all(long) || !is_card(part) {
                continue;
            }
            let span = part[0].start..part[part.len() - 1].end;
            match found.last_mut() {
                Some(last) if span.start < last.end => last.end = last.end.max(span.end),
                _ => found.push(span),
            }
        }
    }
    found
}

/// Luhn-Prüfsumme über alle Ziffern eines Kandidaten.
fn luhn_valid(candidate: &str) -> bool {
    let digits: Vec<u32> = candidate.chars().filter_map(|c| c.to_digit(10)).collect();
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &d)| {
            if i % 2 == 1 {
                let x = d * 2;
                if x > 9 { x - 9 } else { x }
            } else {
                d
            }
        })
        .sum();
    sum % 10 == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_iban_api_key_and_otp() {
        let cfg = DlpConfig::default();
        let sample = "Überweise an DE89 3704 0044 0532 0130 00. Key: sk-proj1234567890abcdefghij. Sicherheitscode: 482910.";
        let res = apply_dlp(sample, &cfg);
        assert!(res.text.contains("[REDACTED:IBAN_1]"));
        assert!(res.text.contains("[REDACTED:API_KEY_1]"));
        assert!(res.text.contains("[REDACTED:OTP_CODE_1]"));
        assert_eq!(res.counts.get("iban"), Some(&1));
        assert_eq!(res.counts.get("api_key"), Some(&1));
        assert_eq!(res.counts.get("otp_code"), Some(&1));
        assert!(!res.truncated);
    }

    #[test]
    fn redacts_cards_with_and_without_separators_only_if_luhn_valid() {
        let cfg = DlpConfig::default();
        let sample = "Karte 4111111111111111, alt 4111 1111 1111 1111, Bestellnr 1234567890123456, Tel 030 1234 5678 90.";
        let res = apply_dlp(sample, &cfg);
        assert!(!res.text.contains("4111111111111111"));
        assert!(!res.text.contains("4111 1111 1111 1111"));
        assert!(res.text.contains("1234567890123456"));
        assert!(res.text.contains("030 1234 5678 90"));
        assert_eq!(res.counts.get("credit_card"), Some(&2));
    }

    #[test]
    fn finds_cards_next_to_other_numbers() {
        let cfg = DlpConfig::default();
        for (sample, expected) in [
            (
                "4111 1111 1111 1111 12/27",
                "[REDACTED:CREDIT_CARD_1] 12/27",
            ),
            ("4111-1111-1111-1111 2027", "[REDACTED:CREDIT_CARD_1] 2027"),
            (
                "Nr 12 4111 1111 1111 1111",
                "Nr 12 [REDACTED:CREDIT_CARD_1]",
            ),
            ("4111111111111111 12 27", "[REDACTED:CREDIT_CARD_1] 12 27"),
            ("3782 822463 10005 1227", "[REDACTED:CREDIT_CARD_1] 1227"),
            ("3056 930902 5904 12/27", "[REDACTED:CREDIT_CARD_1] 12/27"),
            ("41111111 11111111 12/27", "[REDACTED:CREDIT_CARD_1] 12/27"),
            (
                "41111111 11111111 2027 123",
                "[REDACTED:CREDIT_CARD_1] 2027 123",
            ),
            (
                "4111 1111 1111 1111 5555 5555 5555 4444",
                "[REDACTED:CREDIT_CARD_1]",
            ),
            ("2028 4111 1111 1111 1111", "[REDACTED:CREDIT_CARD_1]"),
        ] {
            assert_eq!(redact(sample, &cfg), expected);
        }
    }

    #[test]
    fn redacts_pgp_and_cut_off_private_keys() {
        let cfg = DlpConfig::default();
        let pgp =
            "a -----BEGIN PGP PRIVATE KEY BLOCK-----\nxyz\n-----END PGP PRIVATE KEY BLOCK----- b";
        assert_eq!(redact(pgp, &cfg), "a [REDACTED:PRIVATE_KEY_1] b");
        let cut = "a -----BEGIN RSA PRIVATE KEY-----\nxyz";
        assert_eq!(redact(cut, &cfg), "a [REDACTED:PRIVATE_KEY_1]");
    }

    #[test]
    fn redacts_password_value_but_keeps_keyword() {
        let cfg = DlpConfig::default();
        let sample = "WLAN Passwort: Hund123\nRouter-PIN = 4711\npassword=s3cr3t!";
        let res = apply_dlp(sample, &cfg);
        assert!(res.text.contains("Passwort: [REDACTED:PASSWORD_1]"));
        assert!(res.text.contains("Router-PIN = [REDACTED:PASSWORD_2]"));
        assert!(res.text.contains("password=[REDACTED:PASSWORD_3]"));
        assert!(!res.text.contains("Hund123"));
        assert!(!res.text.contains("s3cr3t"));
    }

    #[test]
    fn respects_disabled_dlp() {
        let cfg = DlpConfig {
            enabled: false,
            ..DlpConfig::default()
        };
        let sample = "DE89 3704 0044 0532 0130 00";
        let res = apply_dlp(sample, &cfg);
        assert_eq!(res.text, sample);
        assert!(res.counts.is_empty());
    }
}
