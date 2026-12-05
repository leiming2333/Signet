import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import RuntimeHarness from "./pages/runtime/RuntimeHarness";
import "./styles.css";
import "./workspace.css";
import "./runtime.css";

createRoot(document.getElementById("root")!).render(
  <StrictMode><RuntimeHarness /></StrictMode>,
);
