import { createRoot } from "react-dom/client";
import { savedTheme, applyTheme } from "./hooks/useTheme";
import { App } from "./App";

import "@xterm/xterm/css/xterm.css";
import "./style.css";
// Applied before the first render so there is no light flash on startup.
applyTheme(savedTheme());
createRoot(document.getElementById("root")!).render(<App />);
