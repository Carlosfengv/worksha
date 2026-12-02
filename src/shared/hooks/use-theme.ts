import { useCallback, useEffect, useState } from "react";

export type AppTheme = "system" | "light" | "dark";
const THEME_KEY = "local-agent.theme";
const THEME_EVENT = "local-agent:theme-change";

function readTheme(): AppTheme {
  const saved = localStorage.getItem(THEME_KEY);
  return saved === "light" || saved === "dark" ? saved : "system";
}

function applyTheme(theme: AppTheme) {
  const dark =
    theme === "dark" ||
    (theme === "system" && matchMedia("(prefers-color-scheme: dark)").matches);
  document.documentElement.classList.toggle("dark", dark);
}

export function useAppTheme() {
  const [theme, setThemeState] = useState<AppTheme>(readTheme);
  const [systemDark, setSystemDark] = useState(
    () => matchMedia("(prefers-color-scheme: dark)").matches,
  );

  useEffect(() => {
    const scheme = matchMedia("(prefers-color-scheme: dark)");
    const sync = () => {
      setSystemDark(scheme.matches);
      applyTheme(readTheme());
    };
    const onCustom = () => {
      const next = readTheme();
      setThemeState(next);
      applyTheme(next);
    };
    sync();
    scheme.addEventListener("change", sync);
    window.addEventListener(THEME_EVENT, onCustom);
    return () => {
      scheme.removeEventListener("change", sync);
      window.removeEventListener(THEME_EVENT, onCustom);
    };
  }, [theme]);

  const setTheme = useCallback((next: AppTheme) => {
    localStorage.setItem(THEME_KEY, next);
    setThemeState(next);
    applyTheme(next);
    window.dispatchEvent(new Event(THEME_EVENT));
  }, []);

  const isDark = theme === "dark" || (theme === "system" && systemDark);

  return { theme, setTheme, isDark };
}
