import "@xyflow/react/dist/style.css";
import { App } from "./App";
import { ApplicationIconSync } from "./components/settings/application-icon-sync";

export function MainWindow() {
  return (
    <>
      <ApplicationIconSync />
      <App />
    </>
  );
}
