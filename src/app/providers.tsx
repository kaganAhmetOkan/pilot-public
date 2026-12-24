import { Theme } from "@radix-ui/themes";
import type { ReactNode } from "react";

import "@radix-ui/themes/styles.css";
import "./app.css";
import { useSystemAppearance } from "./useSystemAppearance";

type AppProvidersProps = {
  children: ReactNode;
};

export function AppProviders({ children }: AppProvidersProps) {
  const appearance = useSystemAppearance();

  return (
    <Theme
      appearance={appearance}
      accentColor="iris"
      grayColor="slate"
      radius="large"
      scaling="100%"
      style={{ height: "100%", minHeight: 0 }}
    >
      {children}
    </Theme>
  );
}
