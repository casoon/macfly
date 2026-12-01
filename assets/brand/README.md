# MacFly – Logo, Favicon, Akzentfarbe

Hier liegen alle Markendateien. Der Ordner ist die einzige Quelle: Die Seite (`site/public/`)
verlinkt auf diese Dateien, kopiert wird nichts von Hand.

Gewählt: Variante 4 „Prompt“ (Wortmarke mit Prompt-Pfeil und Cursor).

## Dateien

| Datei | Zweck |
|---|---|
| `logo.svg` | Wortmarke für hellen Grund (`#151412` + `#1d4ed8`) |
| `logo-dark.svg` | Wortmarke für dunklen Grund (`#f4f1eb` + `#7aa2ff`) |
| `favicon.svg` | Favicon, dunkle Kachel mit Pfeil und Cursor |
| `favicon.ico` | Fallback, 16/32/48 px |
| `favicon-32.png` | PNG-Fallback |
| `apple-touch-icon.png` | 180 px, randlos (iOS rundet selbst) |
| `icon-192.png`, `icon-512.png` | Web-Manifest / größere Verwendungen |
| `og.png` | Vorschaubild für Links, 1200 × 630 (Logo, Tagline, Adresse) |

Die Schrift der Wortmarke (JetBrains Mono Bold, Laufweite −0.04 em) ist in Pfade umgewandelt,
die SVGs brauchen also keine Schriftdatei.

## Akzentfarbe

| Theme | Wert | Kontrast |
|---|---|---|
| hell | `#1d4ed8` | 5.9:1 auf `#f4f1eb` |
| dunkel | `#7aa2ff` | 7.4:1 auf `#151412` |

## Wo es verwendet wird

- **Seite:** `site/astro.config.mjs` (`accent`, `logo`, `favicon`, `ogImage`); die Dateien
  erreicht die Seite über Links in `site/public/`, die auf diesen Ordner zeigen.
- **README:** Logo oben, hell und dunkel über `<picture>`.
