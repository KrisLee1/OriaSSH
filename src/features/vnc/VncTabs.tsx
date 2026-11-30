import { Channel, invoke } from "@tauri-apps/api/core";
import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { useTranslation } from "react-i18next";
import { XIcon } from "lucide-react";
import { Button } from "@/components/ui/button";
import { Tabs, TabsList, TabsTrigger } from "@/components/ui/tabs";
import { VncWorkspaces } from "./VncWorkspaces";
import { formatNativeMessage } from "@/lib/native-message";

export type DesktopTab = {
  id: string;
  title: string;
  endpoint: string;
  hostId: string | null;
  sshUser: string | null;
};
type TabList = { active: string; tabs: DesktopTab[] };

export function VncTabs({
  children,
}: {
  children: (tab: DesktopTab, active: boolean, tabBar: ReactNode) => ReactNode;
}) {
  const { t } = useTranslation("vnc");
  const [list, setList] = useState<TabList>({ active: "", tabs: [] });
  const [error, setError] = useState("");
  const tabList = useRef<HTMLDivElement>(null);
  const restoreFocus = useRef(false);

  useEffect(() => {
    let live = true;
    const updates = new Channel<TabList>();
    updates.onmessage = (next) => {
      if (live) {
        restoreFocus.current = !!tabList.current?.contains(
          document.activeElement,
        );
        setList(next);
        setError("");
      }
    };
    void invoke("vnc_watch_tabs", { updates }).catch((e) => {
      if (live) setError(String(e));
    });
    return () => {
      live = false;
    };
  }, []);
  useLayoutEffect(() => {
    const current = tabList.current?.querySelector<HTMLElement>(
      '[aria-selected="true"]',
    );
    current?.scrollIntoView({ inline: "nearest", block: "nearest" });
    if (restoreFocus.current && document.activeElement === document.body)
      current?.focus();
  }, [list]);

  const tabBar = (
    <TabsList
      ref={tabList}
      variant="line"
      className="terminal-tab-list overlay vnc-tab-list"
      aria-label={t("desktop")}
    >
      {list.tabs.map((tab) => (
        <div key={tab.id} className="terminal-tab-entry">
          <TabsTrigger value={tab.id} title={tab.sshUser ? `${tab.sshUser}@${tab.endpoint}` : tab.endpoint} id={`tab-${tab.id}`}>
            <span className="terminal-tab-label">{tab.title}</span>
          </TabsTrigger>
          <Button
            variant="ghost"
            size="icon-sm"
            aria-label={t("closeTab", { title: tab.title })}
            title={t("closeTab", { title: tab.title })}
            onClick={() =>
              void invoke("vnc_close_tab", { tabId: tab.id }).catch((e) =>
                setError(String(e)),
              )
            }
          >
            <XIcon aria-hidden="true" />
          </Button>
        </div>
      ))}
    </TabsList>
  );
  const selected = list.tabs.find((tab) => tab.id === list.active);
  return (
    <VncWorkspaces preferred={selected?.hostId ?? null}>
      <Tabs
        value={list.active}
        onValueChange={(tabId) => {
          if (tabId && tabId !== list.active)
            void invoke("vnc_select_tab", { tabId }).catch((e) =>
              setError(String(e)),
            );
        }}
      >
        {list.tabs.map((tab) => (
          <div
            key={tab.id}
            role="tabpanel"
            aria-labelledby={`tab-${tab.id}`}
            hidden={tab.id !== list.active}
          >
            {children(tab, tab.id === list.active, tabBar)}
          </div>
        ))}
      </Tabs>
      {error && (
        <div role="alert" className="vnc-error">
          {formatNativeMessage(error)}
        </div>
      )}
    </VncWorkspaces>
  );
}
