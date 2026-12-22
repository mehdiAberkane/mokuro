import type { MacSignature } from "../../types/inventory";
import { isWeakMacSignature } from "../../utils/macSignature";
import { Badge } from "../ui/Badge";
import { Button } from "../ui/Button";

function badgeLabel(mac: MacSignature): string {
  switch (mac.distribution) {
    case "apple":
      return "Apple";
    case "app_store":
      return "Mac App Store";
    case "developer_id":
      return mac.notarized ? "Developer ID, notarisée" : "Developer ID, non notarisée";
    case "ad_hoc":
      return "Signée sans identité";
    case "other":
      return "Certificat non reconnu";
  }
}

export function MacSignatureBadge({ mac }: { mac: MacSignature }) {
  return <Badge tone={isWeakMacSignature(mac) ? "amber" : "emerald"}>{badgeLabel(mac)}</Badge>;
}

export function MacSignatureDetails({
  mac,
  busy,
  onCheckOnline,
}: {
  mac: MacSignature;
  busy: boolean;
  onCheckOnline: () => void;
}) {
  return (
    <>
      {mac.teamId ? (
        <p className="text-zinc-400">
          Équipe : <span className="font-mono text-[11px]">{mac.teamId}</span>
        </p>
      ) : null}
      {mac.notarized === false ? (
        <div className="flex flex-wrap items-center gap-2 pt-1">
          <span className="text-amber-200/90">
            Seules les données présentes sur ce Mac ont été consultées.
          </span>
          <Button variant="secondary" size="sm" disabled={busy} onClick={onCheckOnline}>
            {busy ? "Vérification…" : "Demander à Apple"}
          </Button>
        </div>
      ) : null}
      {mac.distribution !== "ad_hoc" ? (
        <p className="text-[11px] text-zinc-500">
          La révocation du certificat n&apos;est pas contrôlée : cela demanderait un accès au
          réseau.
        </p>
      ) : null}
    </>
  );
}
