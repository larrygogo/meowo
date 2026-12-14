const key = "meowo-last-agent";

export function lastAgent() {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

export function rememberAgent(agent: string | null) {
  try {
    if (agent) localStorage.setItem(key, agent);
    else localStorage.removeItem(key);
  } catch {}
}
