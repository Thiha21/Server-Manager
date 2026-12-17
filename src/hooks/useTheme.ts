import { useState, useEffect } from "react";

export type Theme = "system" | "light" | "dark";
const THEME_KEY = "theme";
export function savedTheme(): Theme {
  try {
    const v = localStorage.getItem(THEME_KEY);
    return v === "light" || v === "dark" ? v : "system";
  } catch {
    return "system";
  }
}
const darkQuery = window.matchMedia("(prefers-color-scheme: dark)");
export function applyTheme(t: Theme) {
  const dark = t === "dark" || (t === "system" && darkQuery.matches);
  document.documentElement.dataset.theme = dark ? "dark" : "light";
}
export function useTheme() {
  const [theme, setThemeState] = useState<Theme>(savedTheme);
  useEffect(() => {
    applyTheme(theme);
    if (theme !== "system") return;
    const follow = () => applyTheme("system");
    darkQuery.addEventListener("change", follow);
    return () => darkQuery.removeEventListener("change", follow);
  }, [theme]);
  function setTheme(t: Theme) {
    try {
      localStorage.setItem(THEME_KEY, t);
    } catch {
      /* storage unavailable: the choice just lasts for this session */
    }
    setThemeState(t);
  }
  return { theme, setTheme };
}
