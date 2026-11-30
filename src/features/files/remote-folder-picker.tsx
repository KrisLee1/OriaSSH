import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { ArrowUpIcon, ChevronRightIcon, FolderIcon } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Modal, ModalActions } from "@/components/tunnel-form";
import { Button } from "@/components/ui/button";
import { agentErrorMessage } from "@/features/agent/agent-message";
import { AuthenticationField } from "@/features/hosts/authentication-field";
import { defaultLoginId } from "@/features/hosts/login-identities";
import { trustHost } from "@/lib/bridge";
import { formatUiError } from "@/lib/ui-message";
import type { Host } from "@/types";
import { api, sorted, type Directory, type Snapshot } from "./api";
import { FilePathNavigation } from "./file-path-navigation";
import { fileAuthenticationHosts } from "./remote-auth";

export function RemoteFolderPicker({
  host,
  hosts,
  agent,
  title,
  description,
  confirmLabel,
  selectionIssue,
  select,
  close,
}: {
  host: Host;
  hosts: Host[];
  agent?: string;
  title: string;
  description: string;
  confirmLabel: string;
  selectionIssue: (path: string) => string | undefined;
  select: (path: string, route: string) => Promise<boolean>;
  close: () => void;
}) {
  const { t } = useTranslation("files");
  const loginId = defaultLoginId(host);
  const mounted = useRef(false);
  const session = useRef<string | null>(null);
  const generation = useRef(0);
  const browsing = useRef<string | null>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const folderList = useRef<HTMLDivElement>(null);
  const [sessionId, setSessionId] = useState<string>();
  const [snapshot, setSnapshot] = useState<Snapshot>();
  const [directory, setDirectory] = useState<Directory>();
  const [loading, setLoading] = useState(false);
  const [saving, setSaving] = useState(false);
  const [trusting, setTrusting] = useState(false);
  const [error, setError] = useState("");
  const [secrets, setSecrets] = useState<Record<string, string>>({});
  const [remember, setRemember] = useState<string[]>([]);
  const current = snapshot?.sessions.find((item) => item.id === sessionId);
  const connected = current?.phase === "connected";
  const update = useCallback((next: Snapshot) => {
    if (mounted.current)
      setSnapshot((before) =>
        !before || next.revision >= before.revision ? next : before,
      );
  }, []);

  const connect = useCallback(
    async (
      credentials: Record<string, string> = {},
      rememberIds: string[] = [],
      route?: string,
      account = loginId,
    ) => {
      const attempt = ++generation.current;
      const previous = session.current;
      session.current = null;
      setSessionId(undefined);
      setDirectory(undefined);
      setError("");
      setLoading(false);
      setSecrets({});
      setRemember([]);
      try {
        if (previous) await api.disconnect(previous);
        if (attempt !== generation.current) return;
        const id = await api.connect(
          host.id,
          credentials,
          rememberIds,
          account,
          route,
          true,
          agent,
        );
        if (attempt !== generation.current) {
          await api.disconnect(id);
          return;
        }
        session.current = id;
        setSessionId(id);
        update(await api.snapshot());
      } catch (err) {
        if (attempt === generation.current) setError(String(err));
      }
    },
    [agent, host.id, loginId, update],
  );

  useEffect(() => {
    mounted.current = true;
    let live = true;
    const listener = listen<Snapshot>(
      "files://snapshot",
      ({ payload }) => {
        if (live) update(payload);
      },
      { target: "main" },
    );
    void listener
      .then(() => {
        if (live) void connect();
      })
      .catch((err) => {
        if (live) setError(String(err));
      });
    return () => {
      live = false;
      mounted.current = false;
      generation.current++;
      void listener.then(
        (stop) => stop(),
        () => {},
      );
      const id = session.current;
      session.current = null;
      if (id) void api.disconnect(id).catch(() => {});
    };
  }, [connect, update]);

  const navigate = useCallback(
    async (path: string, focus = false) => {
      if (!sessionId || browsing.current === sessionId) return false;
      browsing.current = sessionId;
      setLoading(true);
      setError("");
      try {
        const next = await api.list(sessionId, path);
        if (session.current !== sessionId) return false;
        setDirectory(next);
        if (folderList.current) folderList.current.scrollTop = 0;
        if (focus) folderList.current?.focus();
        return true;
      } catch (err) {
        if (session.current === sessionId) setError(String(err));
        return false;
      } finally {
        if (browsing.current === sessionId) browsing.current = null;
        if (session.current === sessionId) setLoading(false);
      }
    },
    [sessionId],
  );

  useEffect(() => {
    if (connected) void navigate("");
  }, [connected, navigate]);

  const authHosts =
    current &&
    (current.phase === "credentialsRequired" ||
      current.error === "authenticationFailed")
      ? fileAuthenticationHosts(current, hosts).filter(
          (item) => item.authMethod !== "agent",
        )
      : [];
  const folders = directory ? sorted(directory.entries, "", true, "name") : [];
  const message = error || current?.error;
  const fileError = message && formatUiError(message, t);
  const unavailable = directory && selectionIssue(directory.path);
  const confirm = async () => {
    if (
      !connected ||
      !directory ||
      !current.routeKey ||
      unavailable ||
      message ||
      loading ||
      saving
    )
      return;
    setSaving(true);
    try {
      if (await select(directory.path, current.routeKey)) close();
    } finally {
      if (mounted.current) setSaving(false);
    }
  };

  return (
    <Modal
      title={title}
      description={description}
      initialFocus={cancel}
      disablePointerDismissal
      close={() => {
        if (!saving) close();
      }}
    >
      {message && (
        <p className="inline-error break-words" role="alert">
          {agent && fileError === message ? agentErrorMessage(message) : fileError}
        </p>
      )}
      {current?.fingerprint ? (
        <div className="grid gap-2">
          <strong>{t("verifyHost")}</strong>
          <span className="text-sm text-muted-foreground">
            {current.endpoint}
          </span>
          <code dir="ltr" className="break-all">
            {current.fingerprint}
          </code>
          <Button
            variant="outline"
            className="justify-self-start"
            disabled={trusting}
            onClick={async () => {
              setTrusting(true);
              setError("");
              try {
                await trustHost(current.id, current.id, current.fingerprint!);
              } catch (err) {
                if (mounted.current) setError(String(err));
              } finally {
                if (mounted.current) setTrusting(false);
              }
            }}
          >
            {t("trust")}
          </Button>
        </div>
      ) : current && authHosts.length ? (
        <form
          onSubmit={(event) => {
            event.preventDefault();
            void connect(
              secrets,
              remember,
              current.routeKey ?? undefined,
              current.loginId,
            );
          }}
        >
          <strong className="mb-2 block">{t("authentication")}</strong>
          {authHosts.map((item) => (
            <AuthenticationField
              key={item.id}
              host={item}
              value={secrets[item.id] || ""}
              onChange={(value) => setSecrets({ ...secrets, [item.id]: value })}
              remember={remember.includes(item.id)}
              onRemember={(value) =>
                setRemember(
                  value
                    ? [...remember, item.id]
                    : remember.filter((id) => id !== item.id),
                )
              }
            />
          ))}
          <Button type="submit" variant="outline">
            {t("connect")}
          </Button>
        </form>
      ) : connected ? (
        <div className="grid min-w-0 gap-2">
          <div className="flex min-w-0 items-center gap-1">
            <Button
              size="icon-sm"
              variant="outline"
              disabled={loading || saving || directory?.path === "/"}
              title={t("up")}
              aria-label={t("up")}
              onClick={() => void navigate(directory?.parent ?? "/")}
            >
              <ArrowUpIcon />
            </Button>
            <FilePathNavigation
              path={directory?.path ?? "/"}
              remote
              disabled={saving}
              loading={loading}
              onNavigate={navigate}
            />
          </div>
          <div
            ref={folderList}
            tabIndex={-1}
            role="region"
            aria-label={directory?.path}
            aria-busy={loading}
            className="max-h-[min(45vh,19rem)] min-w-0 overflow-auto overscroll-contain rounded-md border border-border p-1"
          >
            {loading && (
              <p
                role="status"
                className="px-2 py-1 text-sm text-muted-foreground"
              >
                {t("loading")}
              </p>
            )}
            {!loading && directory && folders.length === 0 && (
              <p className="px-2 py-1 text-sm text-muted-foreground">
                {t("agentAccess.noSubfolders", { ns: "tunnel" })}
              </p>
            )}
            <ul>
              {directory &&
                folders.map((folder) => (
                  <li key={folder.id}>
                    <Button
                      size="sm"
                      variant="ghost"
                      className="w-full justify-start"
                      disabled={loading || saving}
                      onClick={() =>
                        void navigate(
                          `${directory.path.replace(/\/$/, "")}/${folder.name}`,
                          true,
                        )
                      }
                    >
                      <FolderIcon />
                      <span
                        className="flex-1 truncate text-start"
                        dir="auto"
                        title={folder.name}
                      >
                        {folder.name}
                      </span>
                      <ChevronRightIcon className="text-muted-foreground" />
                    </Button>
                  </li>
                ))}
            </ul>
          </div>
          {!loading && unavailable && (
            <p className="text-xs text-muted-foreground">{unavailable}</p>
          )}
        </div>
      ) : message ||
        current?.phase === "disconnected" ||
        current?.phase === "credentialsRequired" ? (
        <Button
          variant="outline"
          className="justify-self-start"
          onClick={() => void connect()}
        >
          {t("connect")}
        </Button>
      ) : (
        <p role="status" className="text-sm text-muted-foreground">
          {t("connecting")}
        </p>
      )}
      <ModalActions>
        <Button ref={cancel} variant="ghost" disabled={saving} onClick={close}>
          {t("cancel")}
        </Button>
        <Button
          disabled={
            !connected ||
            loading ||
            saving ||
            !directory ||
            !current.routeKey ||
            !!unavailable ||
            !!message
          }
          onClick={() => void confirm()}
        >
          {confirmLabel}
        </Button>
      </ModalActions>
    </Modal>
  );
}
