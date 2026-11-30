import React from "react";
import { createRoot } from "react-dom/client";
import { MotionConfig } from "motion/react";
import { i18nReady } from "./i18n";
import "./lib/keyboard-focus";
import { installWebviewGuards } from "./lib/webview-guards";
import "./styles/globals.css";
import "./styles/tunnel.css";
import { bootstrapAideTheme } from "./components/theme/theme-bootstrap";
import { OriaAideThemeProvider } from "./components/theme/aide-theme-provider";
import { isViewerWindow } from "./lib/viewer-window";

bootstrapAideTheme();
installWebviewGuards(document, import.meta.env.PROD);

const content = isViewerWindow()
  ? import("./features/vnc/VncDesktop").then((module) => module.VncDesktop)
  : import("./main-window").then((module) => module.MainWindow);

void Promise.all([content, i18nReady]).then(([WindowContent]) => {
  createRoot(document.getElementById("root")!).render(
    <React.StrictMode>
      <OriaAideThemeProvider>
        <MotionConfig reducedMotion="user">
          <WindowContent />
        </MotionConfig>
      </OriaAideThemeProvider>
    </React.StrictMode>,
  );
});
