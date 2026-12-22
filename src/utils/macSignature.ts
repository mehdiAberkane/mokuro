import type { MacSignature } from "../types/inventory";

/** Application intacte, mais dont l'auteur n'est pas confirmé par Apple. */
export function isWeakMacSignature(mac: MacSignature | undefined): boolean {
  if (!mac) return false;
  return (
    mac.distribution === "ad_hoc" || mac.distribution === "other" || mac.notarized === false
  );
}
