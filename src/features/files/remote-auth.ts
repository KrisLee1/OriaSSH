import {
  defaultLoginId,
  resolvedLogin,
} from "@/features/hosts/login-identities";
import type { Host } from "@/types";
import type { Session } from "./api";

export function fileAuthenticationHosts(session: Session, hosts: Host[]) {
  return session.route.flatMap((id) => {
    const host = hosts.find((candidate) => candidate.id === id);
    const login =
      id === session.hostId
        ? resolvedLogin(host, session.loginId ?? defaultLoginId(host))
        : host;
    return login ? [login] : [];
  });
}
