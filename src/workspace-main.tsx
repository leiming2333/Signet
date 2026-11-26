import { StrictMode } from "react";
import { createRoot } from "react-dom/client";

import WorkspacePage from "./pages/workspace/WorkspacePage";
import "./styles.css";
import "./app.css";
import "./workspace.css";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <WorkspacePage />
  </StrictMode>,
);
