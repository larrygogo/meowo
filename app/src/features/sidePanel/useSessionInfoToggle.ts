import { useState } from "react";
import { useMediaQuery } from "../../views/chat/useMediaQuery";

/** 会话信息栏开关的持久化键（全局一份，不分会话）。 */
export const SESSION_INFO_KEY = "meowo-session-info";
/** 够宽才停靠成一列；窄了改成点标题栏按钮弹浮层。 */
export const SESSION_INFO_WIDE_QUERY = "(min-width: 1100px)";

export type SessionInfoToggle = {
  /** 停靠态的开关（持久化）。 */
  infoOn: boolean;
  /** 浮层态的开关（不持久化）。 */
  infoFloating: boolean;
  setInfoFloating: (open: boolean) => void;
  /** 窗口够宽，停靠显示。 */
  infoWide: boolean;
  /** 当前形态下信息栏是否打开。 */
  open: boolean;
  toggleInfo: () => void;
};

/**
 * 会话信息栏（chat/SessionInfo）：面板收起时露出来。开关全局一份、默认开（同 Kimi）；
 * 窗口窄于 1100px 放不下停靠的一列，改成点按钮弹浮层。
 */
export function useSessionInfoToggle(): SessionInfoToggle {
  const [infoOn, setInfoOn] = useState(() => {
    try { return localStorage.getItem(SESSION_INFO_KEY) !== "0"; } catch { return true; }
  });
  const [infoFloating, setInfoFloating] = useState(false);
  const infoWide = useMediaQuery(SESSION_INFO_WIDE_QUERY);
  const toggleInfo = () => {
    if (!infoWide) { setInfoFloating((open) => !open); return; }
    setInfoOn((on) => {
      try { localStorage.setItem(SESSION_INFO_KEY, on ? "0" : "1"); } catch { /* 存不下就只在本次有效 */ }
      return !on;
    });
  };
  return { infoOn, infoFloating, setInfoFloating, infoWide, open: infoWide ? infoOn : infoFloating, toggleInfo };
}
