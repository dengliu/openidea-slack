import { authorInitials } from "./format";

const AVATAR_PALETTE = [
  { bg: "#2b6cb0", fg: "#ffffff" },
  { bg: "#2f855a", fg: "#ffffff" },
  { bg: "#975a16", fg: "#ffffff" },
  { bg: "#6b46c1", fg: "#ffffff" },
  { bg: "#b83280", fg: "#ffffff" },
  { bg: "#2c7a7b", fg: "#ffffff" },
  { bg: "#c05621", fg: "#ffffff" },
  { bg: "#4a5568", fg: "#ffffff" },
];

function paletteFor(name: string) {
  let hash = 0;
  for (let i = 0; i < name.length; i++) {
    hash = (hash * 31 + name.charCodeAt(i)) | 0;
  }
  return AVATAR_PALETTE[Math.abs(hash) % AVATAR_PALETTE.length]!;
}

export interface AvatarProps {
  name: string;
  src?: string | null;
  size?: "xs" | "sm" | "md";
  /** When provided, renders Slack's cut-out bottom-right presence badge. */
  online?: boolean;
  dndSnoozed?: boolean;
  showPresence?: boolean;
}

export function Avatar({
  name,
  src,
  size = "sm",
  online = false,
  dndSnoozed = false,
  showPresence = false,
}: AvatarProps) {
  const cleanName = name.replace(/^@/, "");
  const colors = paletteFor(cleanName);
  const presenceLabel = dndSnoozed ? "Snoozed" : online ? "Active" : "Away";

  return (
    <span className={`avatar-wrap avatar-${size}`} aria-label={showPresence ? `${cleanName} (${presenceLabel})` : undefined}>
      {src ? (
        <img className="avatar-img" src={src} alt={cleanName} draggable={false} />
      ) : (
        <span
          className="avatar-fallback"
          style={{ backgroundColor: colors.bg, color: colors.fg }}
          aria-hidden="true"
        >
          {authorInitials(cleanName)}
        </span>
      )}
      {showPresence && (
        <span
          className={`avatar-presence ${dndSnoozed ? "snoozed" : online ? "online" : "away"}`}
          title={presenceLabel}
          aria-hidden="true"
        >
          {dndSnoozed ? "z" : null}
        </span>
      )}
    </span>
  );
}
