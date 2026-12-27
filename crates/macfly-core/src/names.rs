//! Vergleich von Namen aus macOS-Apps (Ordner, Postfächer, Konten).
//!
//! Die Apps liefern Umlaute oft zerlegt (a + U+0308), die Config enthält sie meist
//! zusammengesetzt (ä). Jede Schutzregel vergleicht deshalb über [`fold`].

use unicode_normalization::UnicodeNormalization;

/// Vergleichsform: zusammengesetzte Zeichen (NFC), kleingeschrieben.
pub fn fold(s: &str) -> String {
    s.nfc().collect::<String>().to_lowercase()
}

pub fn same_name(a: &str, b: &str) -> bool {
    fold(a) == fold(b)
}

/// Ob `path` der Ordner `parent` ist oder darin liegt. `parent` ist ein Name oder ein Pfad mit
/// `/` und zählt auf jeder Ebene: `Privat` trifft `Privat`, `Arbeit/Privat` und `Privat/Alt`.
pub fn is_within(path: &str, parent: &str) -> bool {
    let parent = fold(parent.trim());
    let parent = parent.trim_matches('/');
    !parent.is_empty() && format!("/{}/", fold(path)).contains(&format!("/{parent}/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_across_case_and_decomposed_umlauts() {
        assert!(same_name("Verträge", "VERTRA\u{308}GE"));
        assert!(!same_name("Vertrag", "Verträge"));
    }

    #[test]
    fn a_blocked_name_covers_every_level_of_a_path() {
        for path in [
            "Privat",
            "privat",
            "Arbeit/Privat",
            "Privat/Alt",
            "A/Privat/B",
        ] {
            assert!(is_within(path, "Privat"), "{path}");
        }
        assert!(is_within("Arbeit/Privat/Alt", "Arbeit/Privat/"));
        assert!(!is_within("Privatkunden", "Privat"));
        assert!(!is_within("Privat", "Arbeit/Privat"));
        assert!(!is_within("Privat", " "));
    }
}
