import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState, type Dispatch, type SetStateAction } from "react";
import { remoteUi } from "../../remoteMode";
import { useSessionReset, type SessionScope } from "../../views/chat/sessionScope";
import { storedViewPref } from "../../views/chat/viewPref";

export type SessionView = "chat" | "terminal";

export function useSessionView({ sessionId, scope, hasTerminal, cliView }: {
  sessionId: number;
  scope: SessionScope;
  hasTerminal: boolean;
  cliView: boolean;
}) {
  const hasTerminalRef = useRef(hasTerminal);
  hasTerminalRef.current = hasTerminal;
  const cliViewRef = useRef(cliView);
  cliViewRef.current = cliView;
  const [view, setViewState] = useState<SessionView>(
    remoteUi() ? "chat" : sessionId < 0 ? storedViewPref() : "chat",
  );
  const chatShown = view === "chat" && !cliView;
  useEffect(() => {
    if (remoteUi() || sessionId === 0) return;
    const report = (chat: boolean | null) => {
      void invoke("report_session_view", { sessionId, chat }).catch(() => {});
    };
    report(chatShown);
    return () => report(null);
  }, [sessionId, chatShown]);
  const setView = useCallback<Dispatch<SetStateAction<SessionView>>>((next) => {
    setViewState((prev) => {
      const resolved = typeof next === "function" ? next(prev) : next;
      if (cliViewRef.current) return remoteUi() ? "chat" : "terminal";
      return (remoteUi() || !hasTerminalRef.current) && resolved === "terminal" ? "chat" : resolved;
    });
  }, []);
  useEffect(() => {
    if (!hasTerminal) setViewState((prev) => (prev === "terminal" ? "chat" : prev));
  }, [hasTerminal]);
  useEffect(() => {
    if (cliView && !remoteUi()) setViewState("terminal");
  }, [cliView]);

  const viewRef = useRef(view);
  viewRef.current = view;
  const terminalEverShownRef = useRef(view === "terminal");
  if (view === "terminal") terminalEverShownRef.current = true;
  const [terminalMonitorNeeded, setTerminalMonitorNeeded] = useState(view === "terminal");
  useSessionReset(scope, () => setTerminalMonitorNeeded(false));
  const terminalMounted = terminalEverShownRef.current || terminalMonitorNeeded;

  return {
    view, setView, viewRef, chatShown,
    terminalEverShownRef, terminalMonitorNeeded, setTerminalMonitorNeeded, terminalMounted,
  };
}
