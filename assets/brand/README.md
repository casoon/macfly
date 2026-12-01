# MacFly – Logo, Favicon, Akzentfarbe

Stand: 01.12.2026 · gewählt: Variante 4 „Prompt" (Wortmarke mit Prompt-Pfeil und Cursor).

> **Hängt am pages-theme-Update.** Die Dateien liegen hier nur bereit. Die Seite unter `site/`
> nutzt noch `@casoon/pages-theme` 0.19.0, und diese Version kennt nur die Option `accent`,
> aber noch kein eigenes Logo und kein eigenes Favicon. Eingebunden wird das Ganze erst, wenn
> die Theme-Version mit Logo-/Favicon-Überschreibung veröffentlicht und hier installiert ist.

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

Die Schrift der Wortmarke (JetBrains Mono Bold, Laufweite −0.04 em) ist in Pfade umgewandelt,
die SVGs brauchen also keine Schriftdatei.

## Akzentfarbe

| Theme | Wert | Kontrast |
|---|---|---|
| hell | `#1d4ed8` | 5.9:1 auf `#f4f1eb` |
| dunkel | `#7aa2ff` | 7.4:1 auf `#151412` |

## Offen, sobald das Theme-Update da ist

1. `@casoon/pages-theme` in `site/` auf die neue Version heben.
2. In `site/astro.config.mjs` die Akzentfarbe setzen (geht technisch schon mit 0.19.0, soll aber
   zusammen mit dem Logo kommen, damit die Seite nicht halb umgestellt ist):
   `accent: { light: '#1d4ed8', dark: '#7aa2ff' }`
3. Logo (hell/dunkel) und Favicon über die neuen Theme-Optionen einbinden. Wie die Optionen
   heißen und wo die Dateien dafür liegen müssen (z. B. `site/public/`), steht in der README der
   neuen Theme-Version; die Dateien von hier dann dorthin kopieren oder verweisen.
4. Vorschaubild (OG-Karte) prüfen: Das Theme setzt dort bisher das CASOON-Logo.
5. Optional: Logo oben in der Repo-README verwenden.
