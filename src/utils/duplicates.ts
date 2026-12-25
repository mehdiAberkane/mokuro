import type { DuplicateGroup } from "../types/inventory";

/**
 * Espace libéré par le retrait des fichiers sélectionnés d'un groupe. Des copies qui partagent
 * leurs blocs (clones APFS, liens physiques) ne libèrent rien tant qu'il en reste une.
 */
export function reclaimedBytes(group: DuplicateGroup, selected: ReadonlySet<string>): number {
  const all = new Set(group.files.map((file) => file.storageId));
  const kept = new Set(
    group.files.filter((file) => !selected.has(file.id)).map((file) => file.storageId),
  );
  return (all.size - kept.size) * group.sizeBytes;
}

/** Vrai si ce fichier est le seul exemplaire non sélectionné : il doit être conservé. */
export function isLastKept(
  group: DuplicateGroup,
  fileId: string,
  selected: ReadonlySet<string>,
): boolean {
  return group.files.every((file) => (file.id === fileId) !== selected.has(file.id));
}

/**
 * Sélectionne toutes les copies sauf la plus ancienne ou la plus récente de chaque groupe. Les
 * groupes dont le retrait ne libérerait rien sont laissés tels quels.
 */
export function selectAllBut(groups: DuplicateGroup[], keep: "oldest" | "newest"): Set<string> {
  return new Set(
    groups.flatMap((group) => {
      if (group.reclaimableBytes === 0) return [];
      const ids = group.files.map((file) => file.id);
      return keep === "oldest" ? ids.slice(1) : ids.slice(0, -1);
    }),
  );
}

/** Retire les fichiers mis à la Corbeille ; un groupe réduit à un exemplaire disparaît. */
export function withoutFiles(
  groups: DuplicateGroup[],
  trashed: ReadonlySet<string>,
): DuplicateGroup[] {
  return groups
    .map((group) => {
      const files = group.files.filter((file) => !trashed.has(file.id));
      if (files.length === group.files.length) return group;
      const storages = new Set(files.map((file) => file.storageId)).size;
      return {
        ...group,
        files,
        reclaimableBytes: Math.max(0, storages - 1) * group.sizeBytes,
      };
    })
    .filter((group) => group.files.length > 1);
}

/** « jpg, .png » → ["jpg", "png"] */
export function parseExtensions(text: string): string[] {
  return [
    ...new Set(
      text
        .split(/[\s,;]+/)
        .map((ext) => ext.replace(/^\*?\./, "").toLowerCase())
        .filter(Boolean),
    ),
  ];
}
