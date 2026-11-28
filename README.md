# Mokuro

Application de bureau native Windows (**Tauri v2 + React 19 + TypeScript + Tailwind CSS v4**) permettant d'inventorier, analyser et gérer tous les **logiciels et jeux vidéo** installés sur votre PC dans un tableau de bord unifié.

## Fonctionnalités visées

- **Inventaire complet Windows** : programmes classiques (Registre `HKLM` / `HKCU` 32 & 64 bits), applications Microsoft Store (AppX/MSIX) et outils installés.
- **Détection des jeux vidéo** : prise en charge de Steam (manifests `.acf` / `libraryfolders.vdf`) puis d'autres launchers PC, avec déduplication intelligente.
- **Analyse du stockage** : emplacement exact d'installation, taille réelle calculée sur disque et répartition par lecteur/catégorie.
- **Métadonnées & activité** : version, éditeur, date d'installation et suivi de la dernière utilisation.
- **Actions rapides** : ouverture du dossier d'installation, recherche instantanée, filtres multi-critères et raccourci de désinstallation.

## Architecture

- **`src/`** : Interface frontend React 19 + TypeScript + Vite + Tailwind CSS v4.
- **`src-tauri/`** : Backend natif Rust (Tauri v2) pour la lecture système Windows, le parsing des manifests de jeux et l'analyse disque.

## Démarrage rapide

```powershell
npm install
npm run tauri dev
```

## Vérifications locales & CI GitHub

```powershell
npm run build
npm run lint
npm audit --audit-level=high
cd src-tauri
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo audit
```

### Sécurité & CI GitHub (`main` + auto-merge)

- **[`.github/workflows/ci.yml`](.github/workflows/ci.yml)** : `checks` (build TS/Vite, ESLint, `npm audit`, `cargo fmt/clippy/test/audit`), `gitleaks` (anti-secrets), `workflows` (Zizmor) et `dependency-review`.
- **[`.github/workflows/codeql.yml`](.github/workflows/codeql.yml)** : analyse SAST CodeQL (`javascript-typescript`, `rust`, `actions`).
- **[`.github/dependabot.yml`](.github/dependabot.yml)** : mises à jour hebdomadaires groupées avec cooldown de 7 jours (`github-actions`, `npm`, `cargo`).
- **GitHub Security** : *Secret Scanning*, *Push Protection*, *Vulnerability Alerts* et *Dependabot Security Updates* activés.
