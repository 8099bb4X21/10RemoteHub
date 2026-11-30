import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { HudWindow } from "./components/HudWindow";
import "./styles.css";

const isHudMode =
  typeof window !== "undefined" && window.location.hash.toLowerCase() === "#hud";

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>{isHudMode ? <HudWindow /> : <App />}</React.StrictMode>
);
