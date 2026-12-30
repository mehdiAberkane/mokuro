import React from "react";
import ReactDOM from "react-dom/client";
import { ErrorBoundary } from "./components/ui/ErrorBoundary";
import { MiniWindow } from "./components/mini/MiniWindow";
import { initTheme } from "./utils/theme";
import "./index.css";

initTheme();

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <ErrorBoundary fullScreen>
      <MiniWindow />
    </ErrorBoundary>
  </React.StrictMode>,
);
