import { useT } from "../../i18n";
import { Lucide } from "../usage/orcaParts";

export function SidebarUsageWarning({ expired, open, onToggle }: {
  expired: readonly { name: string }[];
  open: boolean;
  onToggle: React.MouseEventHandler<HTMLButtonElement>;
}) {
  const t = useT();
  const names = expired.map((provider) => provider.name).join(", ");
  return (
    <button
      type="button"
      className="ou-sidebar-expired"
      aria-haspopup="menu"
      aria-expanded={open}
      aria-label={`${names} · ${t.chat.usageShortExpired}`}
      data-tip={names}
      onClick={onToggle}
    >
      <Lucide name="alert" size={12} />
      <span>{t.chat.usageShortExpired}</span>
    </button>
  );
}
