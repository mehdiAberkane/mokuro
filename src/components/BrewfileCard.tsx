import { Check, Copy, Download } from "lucide-react";
import type { BrewfileResult } from "../utils/brewfile";
import { Badge } from "./ui/Badge";
import { Button } from "./ui/Button";
import { Card } from "./ui/Card";

interface BrewfileCardProps {
  brewfile: BrewfileResult | null;
  copied: boolean;
  onDownload: () => void;
  onCopy: () => void;
}

/** Export du pack au format Homebrew (macOS). Mokuro écrit le fichier et ne lance jamais `brew`. */
export function BrewfileCard({ brewfile, copied, onDownload, onCopy }: BrewfileCardProps) {
  const count = brewfile?.packageCount ?? 0;
  return (
    <Card className="space-y-4">
      <div className="flex items-start justify-between gap-3">
        <div>
          <h3 className="text-sm font-semibold text-white">
            Fichier <code className="text-indigo-300">Brewfile</code> pour Homebrew
          </h3>
          <p className="mt-1 text-xs text-zinc-400">
            Réinstalle vos outils et applications sur un nouveau Mac. À lancer vous-même dans le
            Terminal, depuis le dossier du fichier.
          </p>
        </div>
        <Badge tone={count > 0 ? "indigo" : "neutral"}>{count} paquet(s)</Badge>
      </div>

      <div className="rounded-lg border border-zinc-800 bg-surface-950/90 px-3 py-2 font-mono text-xs text-zinc-300">
        brew bundle --file=Brewfile
      </div>

      <div className="flex flex-wrap items-center gap-2">
        <Button variant="primary" size="sm" onClick={onDownload} disabled={count === 0}>
          <Download className="h-3.5 w-3.5" />
          Exporter le Brewfile
        </Button>
        <Button variant="secondary" size="sm" onClick={onCopy} disabled={count === 0}>
          {copied ? (
            <Check className="h-3.5 w-3.5 text-emerald-400" />
          ) : (
            <Copy className="h-3.5 w-3.5" />
          )}
          {copied ? "Copié" : "Copier le Brewfile"}
        </Button>
      </div>

      {brewfile ? (
        <>
          <p className="text-xs text-zinc-400">
            {brewfile.suggestedCount} cask(s) proposé(s), en commentaire tant que vous ne les ajoutez
            pas · {brewfile.manualCount} élément(s) à installer à la main.
          </p>
          <details className="text-xs text-zinc-400">
            <summary className="cursor-pointer hover:text-zinc-200">Voir le contenu</summary>
            <pre className="mt-2 max-h-64 overflow-auto rounded-lg border border-zinc-800 bg-surface-950/90 p-3 font-mono text-[11px] text-zinc-300">
              {brewfile.content}
            </pre>
          </details>
        </>
      ) : (
        <p className="text-xs text-amber-300/90">
          Cliquez d&apos;abord sur « Détecter les paquets Homebrew » pour préparer le fichier.
        </p>
      )}
    </Card>
  );
}

/** Rappel affiché après l'import d'un Brewfile : son contenu, et ce qu'il faut relire. */
export function ImportedBrewfile({
  content,
  unknownLines,
}: {
  content: string;
  unknownLines: string[];
}) {
  return (
    <Card className="space-y-3">
      <h3 className="text-sm font-semibold text-white">Brewfile importé</h3>
      <p className="text-xs text-zinc-400">
        Mokuro ne l&apos;exécute pas. Pour tout installer, lancez cette commande dans le Terminal,
        depuis le dossier du fichier :
      </p>
      <div className="rounded-lg border border-zinc-800 bg-surface-950/90 px-3 py-2 font-mono text-xs text-zinc-300">
        brew bundle --file=Brewfile
      </div>
      {unknownLines.length > 0 ? (
        <div
          role="alert"
          className="space-y-1 rounded-xl border border-amber-500/30 bg-amber-500/10 px-4 py-3 text-xs text-amber-200"
        >
          <p>
            {unknownLines.length} ligne(s) non reconnue(s). Un Brewfile peut contenir du code :
            relisez-les avant de lancer la commande.
          </p>
          <pre className="max-h-32 overflow-auto font-mono">{unknownLines.join("\n")}</pre>
        </div>
      ) : null}
      <pre className="max-h-64 overflow-auto rounded-lg border border-zinc-800 bg-surface-950/90 p-3 font-mono text-[11px] text-zinc-300">
        {content}
      </pre>
    </Card>
  );
}
