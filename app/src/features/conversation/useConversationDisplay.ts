import { useEffect, useState } from "react";

export function useStartingSlow(sessionId: number): boolean {
  const [startingSlow, setStartingSlow] = useState(false);
  useEffect(() => {
    setStartingSlow(false);
    if (sessionId >= 0) return;
    const timer = window.setTimeout(() => setStartingSlow(true), 8_000);
    return () => window.clearTimeout(timer);
  }, [sessionId]);
  return startingSlow;
}
