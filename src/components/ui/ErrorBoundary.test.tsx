import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { ErrorBoundary } from "./ErrorBoundary";

function FaultyComponent({ shouldThrow }: { shouldThrow: boolean }) {
  if (shouldThrow) {
    throw new Error("Défaillance simulée du rendu");
  }
  return <p>Contenu opérationnel</p>;
}

afterEach(() => {
  cleanup();
});

describe("ErrorBoundary", () => {
  it("rend ses enfants normalement lorsqu'aucune erreur ne survient", () => {
    render(
      <ErrorBoundary>
        <FaultyComponent shouldThrow={false} />
      </ErrorBoundary>,
    );

    expect(screen.getByText("Contenu opérationnel")).toBeTruthy();
  });

  it("capture une erreur de rendu, affiche le message de secours et permet de réessayer", () => {
    const consoleSpy = vi.spyOn(console, "error").mockImplementation(() => {});
    const onReset = vi.fn();

    let shouldThrow = true;
    function ToggleableFaulty() {
      return <FaultyComponent shouldThrow={shouldThrow} />;
    }

    const { rerender } = render(
      <ErrorBoundary sectionLabel="Stockage" onReset={onReset}>
        <ToggleableFaulty />
      </ErrorBoundary>,
    );

    expect(screen.getByRole("alert")).toBeTruthy();
    expect(screen.getByText(/Une erreur est survenue dans « Stockage »/i)).toBeTruthy();
    expect(screen.getByText("Défaillance simulée du rendu")).toBeTruthy();

    shouldThrow = false;
    fireEvent.click(screen.getByRole("button", { name: /Réessayer/i }));
    rerender(
      <ErrorBoundary sectionLabel="Stockage" onReset={onReset}>
        <ToggleableFaulty />
      </ErrorBoundary>,
    );

    expect(onReset).toHaveBeenCalledTimes(1);
    expect(screen.getByText("Contenu opérationnel")).toBeTruthy();

    consoleSpy.mockRestore();
  });
});
