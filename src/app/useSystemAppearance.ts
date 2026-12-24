import { useEffect, useState } from "react";

export type SystemAppearance = "light" | "dark";

const DARK_QUERY = "(prefers-color-scheme: dark)";

function readSystemAppearance(): SystemAppearance {
  return window.matchMedia(DARK_QUERY).matches ? "dark" : "light";
}

/** Follows OS light/dark via `prefers-color-scheme`; updates live on change. */
export function useSystemAppearance(): SystemAppearance {
  const [appearance, setAppearance] = useState<SystemAppearance>(
    readSystemAppearance,
  );

  useEffect(() => {
    const media = window.matchMedia(DARK_QUERY);
    const onChange = (event: MediaQueryListEvent) => {
      setAppearance(event.matches ? "dark" : "light");
    };
    media.addEventListener("change", onChange);
    return () => {
      media.removeEventListener("change", onChange);
    };
  }, []);

  return appearance;
}
