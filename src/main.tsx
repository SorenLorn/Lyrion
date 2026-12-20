import React from "react";
import { createRoot } from "react-dom/client";
import { App } from "./app/App";
import "./styles/base.css";

const container = document.getElementById("root");
if (!container) {
  throw new Error("Lyrion root container is missing");
}

createRoot(container).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
