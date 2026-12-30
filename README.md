# Mokuro

Application de bureau native Windows (**Tauri v2 + React 19 + TypeScript + Tailwind CSS v4**) permettant d'inventorier, analyser et gérer tous les **logiciels et jeux vidéo** installés sur votre PC dans un tableau de bord unifié.

## Fonctionnalités visées

- **Inventaire complet Windows** : programmes classiques (Registre `HKLM` / `HKCU` 32 & 64 bits), applications Microsoft Store (AppX/MSIX) et outils installés.
- **Détection des jeux vidéo** : prise en charge de Steam (manifests `.acf` / `libraryfolders.vdf`) puis d'autres launchers PC, avec déduplication intelligente.
- **Bilan de santé** : en une seule vérification, l'espace récupérable, les mises à jour, les éléments lancés au démarrage et les logiciels anciens ou non signés. Aucun score, et rien n'est nettoyé sans confirmation.
- **Analyse du stockage** : emplacement exact d'installation, taille réelle calculée sur disque et répartition par lecteur/catégorie.
- **Fichiers en double** : recherche des fichiers au contenu strictement identique (SHA-256) dans les dossiers choisis, avec au moins un exemplaire toujours conservé et envoi vers la Corbeille uniquement ; les clones APFS, qui n'occupent pas de place en plus, sont signalés.
- **Extensions de navigateurs** : inventaire en lecture seule des extensions de Chrome, Edge, Brave, Opera, Firefox et Safari (macOS), avec leur profil, leur origine et leurs autorisations sensibles. Mokuro ne les modifie pas : il ouvre le navigateur, où vous décidez.
- **Activité du PC en direct** : sur le tableau de bord, suivi en temps réel (actualisation toutes les 4 s, arrêté dès qu'on quitte la vue) de la RAM, du processeur, du swap, de la courbe des dernières minutes et du top 5 des applications les plus gourmandes (en lecture seule, sans chemin ni ligne de commande).
- **Métadonnées & activité** : version, éditeur, date d'installation et suivi de la dernière utilisation.
- **Actions rapides** : ouverture du dossier d'installation, recherche instantanée, filtres multi-critères et raccourci de désinstallation.
- **Widget macOS** (bureau et Centre de notifications, macOS 14+) : espace disque libre et nombre d'éléments ; le format moyen ajoute la température de la puce et la mémoire utilisée, le grand ajoute les totaux, les mises à jour disponibles et les éléments les plus volumineux.

## Architecture

- **`src/`** : Interface frontend React 19 + TypeScript + Vite + Tailwind CSS v4.
- **`src-tauri/`** : Backend natif Rust (Tauri v2) pour la lecture système Windows, le parsing des manifests de jeux et l'analyse disque.
- **`macos-widget/`** : extension WidgetKit en Swift, compilée sans projet Xcode par `macos-widget/build.sh` (outils en ligne de commande suffisants) et copiée dans `Mokuro.app/Contents/PlugIns` lors de `tauri build`. Elle lit en direct l'espace disque, la température de la puce et la mémoire utilisée ; son seul accès hors de son bac à sable est `~/Library/Application Support/com.mokuro.app/widget/summary.json`, que Mokuro écrit à la fin de chaque scan (sans chemin, et sans nom en mode confidentialité).

## Démarrage rapide

```powershell
npm install
npm run tauri dev
```

Le portage macOS est en cours : l'application se compile et se lance (`npm run tauri build -- --bundles app`), mais l'inventaire y est encore vide.

## Vérifications locales & CI GitHub

```powershell
npm run build
npm run lint
npm run test:coverage   # tests + couverture de l'interface (rapport HTML dans coverage/)
npm audit --audit-level=high
cd src-tauri
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo audit
```

### Sécurité & CI GitHub (`main` + auto-merge)

- **[`.github/workflows/ci.yml`](.github/workflows/ci.yml)** : `build-test` sur `windows-latest` et `macos-latest` (build TS/Vite, ESLint, Vitest, `cargo fmt/clippy/test` ; `npm audit`, `cargo audit --deny yanked` et génération/validation des SBOM CycloneDX 1.5 une seule fois, sous Windows ; couverture Vitest et `cargo-llvm-cov` mesurée sous Windows et affichée dans le résumé du workflow, sans seuil), `checks` (vert si toutes les plateformes le sont), `gitleaks` (anti-secrets), `workflows` (Zizmor) et `dependency-review`.
- **[`.github/workflows/codeql.yml`](.github/workflows/codeql.yml)** : analyse SAST CodeQL (`javascript-typescript`, `rust` sur `windows-latest` et `macos-latest`, `actions`).
- **[`.github/workflows/release.yml`](.github/workflows/release.yml)** : build et signature Minisign des installeurs Windows (`.exe` NSIS & `.msi`) et macOS Apple Silicon (`.dmg` + archive `.app.tar.gz` de l'updater, signature ad hoc sans notarisation), génération d'un seul `latest.json` pour les deux plateformes (updater intégré), de `SHA256SUMS.txt` et des SBOM CycloneDX 1.5 (npm + Rust), attestations GitHub de provenance (`actions/attest-build-provenance`) et de SBOM (`actions/attest-sbom`), publication sur GitHub Releases à chaque tag `vX.Y.Z`.
- **[`.github/dependabot.yml`](.github/dependabot.yml)** : mises à jour hebdomadaires groupées avec cooldown de 7 jours (`github-actions`, `npm`, `cargo`).
- **GitHub Security** : *Secret Scanning*, *Push Protection*, *Vulnerability Alerts* et *Dependabot Security Updates* activés.

### Vérification des installeurs (SmartScreen, SHA-256 et provenance)

Les installeurs Windows (`.exe` / `.msi`) ne portent pas encore de signature **Authenticode** (une demande gratuite open-source comme SignPath ou Azure Trusted Signing est envisagée ; la signature Minisign sécurise déjà les mises à jour internes). Au premier téléchargement, Windows SmartScreen peut donc afficher un avertissement.

Pour vérifier l'intégrité et la provenance exacte d'un installeur téléchargé depuis GitHub Releases :

```powershell
# 1. Vérifier l'empreinte SHA-256 par rapport à SHA256SUMS.txt
Get-FileHash .\Mokuro_0.10.0_x64-setup.exe -Algorithm SHA256

# 2. Vérifier l'attestation de provenance GitHub (build reproductible depuis ce dépôt)
gh attestation verify .\Mokuro_0.10.0_x64-setup.exe --repo mehdiAberkane/mokuro
```

## Publier une nouvelle release (Windows et macOS)

```powershell
# 1. Mettre à jour la version partout (package.json, tauri.conf.json, Cargo.toml + locks)
npm run release:bump 0.2.0

# 2. Commiter, taguer et pousser (déclenche .github/workflows/release.yml)
git add package.json package-lock.json src-tauri/tauri.conf.json src-tauri/Cargo.toml src-tauri/Cargo.lock
git commit -m "chore: release v0.2.0"
git tag v0.2.0
git push origin main v0.2.0
```

Une fois la GitHub Release publiée, toute instance de Mokuro installée sur Windows ou sur macOS détecte automatiquement la mise à jour depuis **Paramètres → Mises à jour de l'application**.

Sur macOS, le `.dmg` n'est pas encore notarisé (MOK-56) : la toute première installation s'ouvre par clic droit → **Ouvrir** sur `Mokuro.app`. Les versions suivantes s'installent depuis l'application.
