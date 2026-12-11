import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "../shared/theme.css";
import { FileApp } from "./FileApp";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <FileApp />
  </StrictMode>,
);
