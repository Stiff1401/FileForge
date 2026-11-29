# FileForge

Lokale Windows-Desktop-App (Tauri v2 + React) für Speicheranalyse, laufwerksübergreifende SHA-256-Deduplizierung, Inhalts-Klassifizierung und sichere Konsolidierung in einen Ziel-Tresor. Die vollständige Spezifikation steht in [CLAUDE.md](CLAUDE.md).

## Stand

**Phase 1 – Grundgerüst & Speicher:** Tauri-v2-Projekt, SQLite-Index (`fileforge.db`, WAL) mit Schema-Migrationen, CRUD für Quellen/Ziel (`roots`), Dark-Shell mit Sidebar und Statusleiste, Ansicht „1. Laufwerke & Scan“.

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

Die Index-Datenbank liegt unter `%APPDATA%\de.stiff1401.fileforge\fileforge.db`. FileForge verändert oder löscht in Phase 1 keine Dateien auf den Laufwerken.

## Aufbau

```
src/                    React-Frontend
  components/           Sidebar, Statusleiste, Karten, Eingabeleiste
  views/                DrivesView (Ansicht 1), Platzhalter für Phase 2–5
  lib/                  Typisierte Tauri-Aufrufe, Formatierung, Navigation
src-tauri/src/
  db/                   SQLite: Verbindung + Migrationen, roots-CRUD, Statistik
  paths.rs              Normalisierung von Laufwerks-, UNC- und \\?\-Pfaden
  fs_probe.rs           Erreichbarkeit + freier Speicher (mit Timeout für Netzwerkpfade)
  volumes.rs            Erkannte Laufwerke
  ollama.rs             Verbindungstest zu Ollama (localhost:11434)
  commands.rs           Tauri-Commands
assets/                 Logo-Quelle für `npx tauri icon`
```
