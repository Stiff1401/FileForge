# FileForge

Lokale Windows-Desktop-App (Tauri v2 + React) für Speicheranalyse, laufwerksübergreifende SHA-256-Deduplizierung, Inhalts-Klassifizierung und sichere Konsolidierung in einen Ziel-Tresor. Die vollständige Spezifikation steht in [CLAUDE.md](CLAUDE.md).

## Stand

- **Phase 1 – Grundgerüst & Speicher:** Tauri-v2-Projekt, SQLite-Index (`fileforge.db`, WAL) mit Schema-Migrationen, CRUD für Quellen/Ziel (`roots`), Dark-Shell mit Sidebar und Statusleiste, Ansicht „1. Laufwerke & Scan“.
- **Phase 2 – Scanner & TreeSize:** paralleler Scanner (jwalk + rayon) mit Live-Fortschritt, Pause und Abbruch; Ordnergrößen bottom-up im Index; Ansicht „2. TreeSize Analyse“ mit Ring-Diagramm, Treemap, Baumtabelle und den 100 größten Dateien; Rechtsklick „Im Explorer zeigen“ und „Von Konsolidierung ausschließen“.
- **Phase 3 – Duplikatsuche:** 3-Stufen-Pipeline (gleiche Größe → blake3 über Anfang/Ende → SHA-256) mit Fortschritt, Pause und Abbruch; Auswahl der zu behaltenden Kopie (Ziel-Tresor > Quellen-Priorität > ältestes Datum, manuell überschreibbar); Hashes bleiben bei Neu-Scans erhalten, solange Größe und Änderungsdatum gleich sind; Ansicht „3. Duplikate“ mit Kennzahlen, Ersparnis je Laufwerk, Gruppenliste und Export `duplicates_report.csv`.
- **Phase 4 – Klassifizierung & Sortier-Regeln:** Bilder nach Hoch-/Querformat/Quadratisch (Header, EXIF-Drehung) mit Aufnahmedatum aus EXIF; Dokumente über die ersten 2.000 Zeichen Text (PDF, Word, Text) mit deutschen/englischen Stichwort-Regeln, Absender- und Datumserkennung, optional Windows-OCR für gescannte PDFs und lokales Ollama; Tabellen, Apps, Musik, Videos nach Endung. Läuft im Hintergrund pro Laufwerk, nur lesend, nur eindeutige Dateien, Ergebnisse bleiben bei Neu-Scans erhalten. Ansicht „4. Sortier-Regeln“ mit editierbarem Ordner-Blueprint (Regeln, Platzhalter wie `{year}`/`{orientation}`/`{doc_category}`, Umbenennungs-Vorlagen), Live-Vorschau der Zielstruktur und Kategorie-/Stichwort-Editor.
- **Phase 5 – Vorschau, Kopieren & Rückgängig:** Dry-Run erzeugt den vollständigen Migrationsplan im Index (Zielpfad je Datei aus dem Blueprint, Duplikate nach eingestellter Aktion überspringen/Quarantäne/Hardlink, Ausschlüsse, Namenskonflikte mit „(2)“ oder überspringen) ohne die Platte anzufassen. Kopieren läuft im Hintergrund mit Pause/Abbruch/Fortsetzen, schreibt erst `.fileforge-part` und benennt nach vollständigem Schreiben um, übernimmt das Änderungsdatum und prüft optional jede Kopie per SHA-256. Jede Änderung steht in `transaction_log`; „Rückgängig machen“ entfernt nur Dateien und leere Ordner dieses Laufs, die seitdem unverändert sind. Quellen werden nie verändert, Cloud-Platzhalter nicht geöffnet. Ansicht „5. Vorschau & Start“ mit Kennzahlen, Platzbedarf, virtualisierter Plan-Tabelle, Verlauf und CSV-Bericht.

## Entwickeln

Voraussetzungen (Windows): [Rust](https://rustup.rs), Node.js 20+, WebView2 (bei Windows 10/11 vorinstalliert) und die „Desktop development with C++“-Build-Tools.

```powershell
npm install
npm run tauri dev      # App mit Hot-Reload starten
npm run tauri build    # Installer (NSIS/MSI) unter src-tauri/target/release/bundle
```

Tests und Checks:

```powershell
cd src-tauri; cargo test; cargo clippy --all-targets
npm run typecheck
```

Scan-Geschwindigkeit an einem echten Ordner messen:

```powershell
cd src-tauri; $env:FF_PERF_DIR="D:\"; cargo test --release perf -- --ignored --nocapture
```

Duplikatsuche an echten Ordnern messen (Ordner dürfen sich nicht überlappen):

```powershell
cd src-tauri; $env:FF_PERF_DIRS="D:\BackUp1;E:\BackUp2"; cargo test --release dedupe_real -- --ignored --nocapture
```

Die Index-Datenbank liegt unter `%APPDATA%\de.stiff1401.fileforge\fileforge.db`. FileForge liest beim Scan nur Dateiinformationen, die Duplikatsuche öffnet Dateien nur zum Lesen. Es werden keine Dateien auf den Laufwerken verändert oder gelöscht.

## Aufbau

```
src/                    React-Frontend
  components/           Sidebar, Statusleiste, Karten, Eingabeleiste
  components/treesize/  Ring-Diagramm, Treemap, Baumtabelle, Top 100, Kontextmenü
  hooks/                useScan, useDedupe (Events), useElementSize
  views/                DrivesView (1), TreeSizeView (2), DuplicatesView (3), Platzhalter für Phase 4–5
  lib/                  Typisierte Tauri-Aufrufe, Formatierung, Navigation
src-tauri/src/
  db/                   SQLite: Verbindung + Migrationen, roots-CRUD, Statistik, TreeSize-Abfragen, Duplikatgruppen, Einstellungen
  scan/                 Paralleler Walker, Speichern in SQLite, Scan-Steuerung + Events
  dedupe/               Hashing (blake3/SHA-256) und Duplikat-Pipeline + Events
  jobs.rs               Sperre: immer nur ein Scan oder eine Duplikatsuche gleichzeitig
  paths.rs              Normalisierung von Laufwerks-, UNC- und \\?\-Pfaden
  fs_probe.rs           Erreichbarkeit + freier Speicher (mit Timeout für Netzwerkpfade)
  volumes.rs            Erkannte Laufwerke
  ollama.rs             Verbindungstest zu Ollama (localhost:11434)
  commands.rs           Tauri-Commands
assets/                 Logo-Quelle für `npx tauri icon`
```
