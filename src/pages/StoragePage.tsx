import { HardDrive } from "lucide-react";
import { EmptyState } from "../components/ui/EmptyState";

export function StoragePage() {
  return (
    <div className="mx-auto max-w-6xl space-y-6">
      <EmptyState
        icon={HardDrive}
        title="Analyse du stockage par disque"
        description="Cette vue affichera la répartition exacte de l'espace occupé par lecteur (C:, D:, …), le poids des logiciels face aux jeux vidéo et le top des programmes les plus volumineux."
      />
    </div>
  );
}
