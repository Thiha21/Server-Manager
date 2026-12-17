import {
  Server as ServerIcon,
  Package,
  Terminal,
  FolderOpen,
  Monitor,
} from "lucide-react";

export type Page = "servers" | "builds" | "files" | "terminal";
export function Sidebar({
  page,
  onNavigate,
}: {
  page: Page;
  onNavigate: (page: Page) => void;
}) {
  return (
    <aside>
      <div className="brand">
        <svg width="34" height="34" viewBox="0 0 34 34" aria-hidden="true">
          <rect width="34" height="34" rx="9" fill="#2e4058" />
          <rect x="7" y="8" width="20" height="5" rx="2" fill="#4a6385" />
          <rect x="7" y="15" width="20" height="5" rx="2" fill="#4a6385" />
          <rect x="7" y="22" width="20" height="5" rx="2" fill="#4a6385" />
          <circle cx="10.5" cy="10.5" r="1.3" fill="#ffc14e" />
          <circle cx="10.5" cy="17.5" r="1.3" fill="#7cc896" />
          <circle cx="10.5" cy="24.5" r="1.3" fill="#ffc14e" />
        </svg>
        <span>
          Server
          <b>Manager</b>
        </span>
      </div>
      <nav>
        {(
          [
            ["servers", ServerIcon, "Servers"],
            ["files", FolderOpen, "Files"],
            ["terminal", Terminal, "Terminal"],
            ["builds", Package, "Client Builds"],
          ] as const
        ).map(([p, Icon, title]) => (
          <button
            className={page === p ? "selected" : ""}
            key={p}
            onClick={() => {
              onNavigate(p);
            }}
          >
            <Icon size={18} />
            {title}
          </button>
        ))}
      </nav>
      <div className="machine">
        <Monitor size={16} /> Local workspace
      </div>
    </aside>
  );
}
