import { Component, type ErrorInfo, type ReactNode } from "react";
import { AlertTriangle, RotateCcw } from "lucide-react";
import { Button } from "./Button";

interface ErrorBoundaryProps {
  children: ReactNode;
  /** Affiche une mise en page plein écran (utile pour la racine dans main.tsx). */
  fullScreen?: boolean;
  /** Libellé contextuel optionnel (ex. nom de la vue en erreur). */
  sectionLabel?: string;
  /** Callback invoqué lors d'un clic sur « Réessayer ». */
  onReset?: () => void;
}

interface ErrorBoundaryState {
  hasError: boolean;
  errorMessage: string | null;
}

export class ErrorBoundary extends Component<ErrorBoundaryProps, ErrorBoundaryState> {
  state: ErrorBoundaryState = {
    hasError: false,
    errorMessage: null,
  };

  static getDerivedStateFromError(error: unknown): ErrorBoundaryState {
    const message =
      error instanceof Error
        ? error.message
        : typeof error === "string" && error.trim().length > 0
          ? error
          : "Erreur inattendue lors du rendu de l'interface.";
    return {
      hasError: true,
      errorMessage: message,
    };
  }

  componentDidCatch(error: Error, info: ErrorInfo) {
    console.error("[Mokuro ErrorBoundary]", error, info.componentStack);
  }

  private handleReset = () => {
    this.setState({ hasError: false, errorMessage: null });
    this.props.onReset?.();
  };

  private handleReload = () => {
    window.location.reload();
  };

  render() {
    if (!this.state.hasError) {
      return this.props.children;
    }

    const { fullScreen = false, sectionLabel } = this.props;
    const containerClass = fullScreen
      ? "flex min-h-screen w-full items-center justify-center bg-surface-950 p-6 text-zinc-100"
      : "mx-auto my-8 flex max-w-2xl items-center justify-center p-4 text-zinc-100";

    return (
      <div className={containerClass} role="alert">
        <div className="w-full max-w-lg rounded-2xl border border-rose-500/30 bg-surface-900/95 p-6 shadow-xl shadow-black/40">
          <div className="flex items-start gap-3.5">
            <div className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl border border-rose-500/35 bg-rose-500/15 text-rose-400">
              <AlertTriangle className="h-5 w-5" aria-hidden="true" />
            </div>
            <div className="min-w-0 flex-1 space-y-2">
              <h2 className="text-base font-semibold text-white">
                {sectionLabel
                  ? `Une erreur est survenue dans « ${sectionLabel} »`
                  : "Une erreur inattendue est survenue"}
              </h2>
              <p className="text-sm text-zinc-400">
                L&apos;interface a intercepté un incident d&apos;affichage pour éviter un blocage
                complet de Mokuro.
              </p>
              {this.state.errorMessage ? (
                <pre className="mt-3 max-h-32 overflow-auto rounded-lg border border-zinc-800 bg-surface-950/90 p-3 font-mono text-xs text-rose-200 whitespace-pre-wrap break-words">
                  {this.state.errorMessage}
                </pre>
              ) : null}
              <div className="flex flex-wrap items-center gap-2 pt-3">
                <Button variant="primary" size="sm" onClick={this.handleReset}>
                  <RotateCcw className="h-3.5 w-3.5" aria-hidden="true" />
                  Réessayer
                </Button>
                <Button variant="secondary" size="sm" onClick={this.handleReload}>
                  Recharger l&apos;application
                </Button>
              </div>
            </div>
          </div>
        </div>
      </div>
    );
  }
}
