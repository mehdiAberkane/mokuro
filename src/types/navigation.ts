export type PageId =
  | "dashboard"
  | "health"
  | "programs"
  | "games"
  | "storage"
  | "cleanup"
  | "evolution"
  | "leftovers"
  | "system-clean"
  | "startup"
  | "extensions"
  | "virtualization"
  | "updates"
  | "reinstall"
  | "uninstall"
  | "restore"
  | "settings";

export interface PageMeta {
  id: PageId;
  label: string;
  title: string;
  subtitle: string;
}

export const PAGE_META: Record<PageId, PageMeta> = {
  dashboard: {
    id: "dashboard",
    label: "Tableau de bord",
    title: "Tableau de bord",
    subtitle: "Vue d'ensemble des logiciels, jeux vidéo et stockage de votre PC",
  },
  health: {
    id: "health",
    label: "Bilan de santé",
    title: "Bilan de santé",
    subtitle: "Espace récupérable, mises à jour, démarrage et logiciels à surveiller en une seule vérification",
  },
  programs: {
    id: "programs",
    label: "Logiciels",
    title: "Logiciels installés",
    subtitle: "Applications détectées avec emplacement, taille et version",
  },
  games: {
    id: "games",
    label: "Jeux vidéo",
    title: "Bibliothèque de jeux",
    subtitle: "Jeux installés via Steam et autres launchers, sans doublons",
  },
  storage: {
    id: "storage",
    label: "Stockage",
    title: "Analyse du stockage",
    subtitle: "Répartition de l'espace disque par volume et par catégorie",
  },
  cleanup: {
    id: "cleanup",
    label: "Libérer de l'espace",
    title: "Assistant « Libérer de l'espace »",
    subtitle: "Suggestions classées par gain et risque, caches reconstructibles et doublons",
  },
  evolution: {
    id: "evolution",
    label: "Évolution",
    title: "Évolution de l'inventaire",
    subtitle: "Ce qui a été installé, retiré, mis à jour ou a grossi entre deux scans",
  },
  leftovers: {
    id: "leftovers",
    label: "Résidus",
    title: "Résidus orphelins",
    subtitle: "Dossiers laissés par d'anciennes installations (Corbeille réversible)",
  },
  "system-clean": {
    id: "system-clean",
    label: "Nettoyage système",
    title: "Nettoyage système & caches",
    subtitle: "Fichiers temporaires, miniatures, journaux, Corbeille et caches développeur vérifiés avant suppression",
  },
  startup: {
    id: "startup",
    label: "Démarrage",
    title: "Programmes au démarrage",
    subtitle: "Activer ou désactiver les applications lancées au démarrage de façon 100 % réversible",
  },
  extensions: {
    id: "extensions",
    label: "Extensions",
    title: "Extensions de navigateurs",
    subtitle: "Ce qui est installé dans vos navigateurs, et ce que chaque extension peut lire ou modifier",
  },
  virtualization: {
    id: "virtualization",
    label: "Virtualisation",
    title: "Machines virtuelles & Docker",
    subtitle: "Recense les VM (VMware, VirtualBox, Hyper-V/WSL, UTM, Parallels) et images/conteneurs Docker avec leur taille et dernière utilisation",
  },
  updates: {
    id: "updates",
    label: "Mises à jour",
    title: "Centre de mises à jour & Obsolescence",
    subtitle: "Mises à jour logicielles via le gestionnaire de paquets et détection des programmes non mis à jour depuis plus de 2 ans",
  },
  reinstall: {
    id: "reinstall",
    label: "Pack & Diff PC",
    title: "Pack de réinstallation & PC Diff",
    subtitle: "Export winget ou Brewfile, JSON anonymisé et comparateur inter-machines",
  },
  uninstall: {
    id: "uninstall",
    label: "File & journal",
    title: "Désinstallation en lot & journal",
    subtitle: "File d'attente séquentielle avec vérification des commandes et historique local anonymisable",
  },
  restore: {
    id: "restore",
    label: "Restaurer",
    title: "Restaurer & filets de sécurité",
    subtitle: "Sauvegardes .reg, archives de résidus, sauvegardes de jeux et démarrage désactivé au même endroit",
  },
  settings: {
    id: "settings",
    label: "Paramètres",
    title: "Paramètres",
    subtitle: "Préférences d'analyse, sources actives et informations sur Mokuro",
  },
};
