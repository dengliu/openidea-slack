import { Avatar } from "../shared/Avatar";
import { resolveSlackEmoji } from "../shared/emoji";
import { UsersGroupIcon } from "../shared/icons";
import type { UserView } from "../shared/types";

export interface MentionOption {
  id: string;
  label: string;
  secondary: string;
  slackToken: string;
  isBroadcast?: boolean;
  user?: UserView;
}

export function buildMentionOptions(
  candidates: readonly UserView[],
  currentUserId: string,
  query: string,
  includeBroadcasts: boolean,
): MentionOption[] {
  const q = query.trim().toLowerCase();
  const options: MentionOption[] = [];

  for (const user of candidates) {
    const isMe = user.id === currentUserId;
    const display = user.displayName;
    const handle = user.username || display;
    if (
      q &&
      !display.toLowerCase().includes(q) &&
      !handle.toLowerCase().includes(q) &&
      !(user.title?.toLowerCase().includes(q) ?? false)
    ) {
      continue;
    }
    options.push({
      id: user.id,
      label: isMe ? `${display} (you)` : display,
      secondary: handle !== display ? handle : display,
      slackToken: `<@${user.id}>`,
      user,
    });
  }

  if (includeBroadcasts) {
    const broadcasts: MentionOption[] = [
      {
        id: "broadcast:here",
        label: "here",
        secondary: "Notify every online member in this channel",
        slackToken: "<!here>",
        isBroadcast: true,
      },
      {
        id: "broadcast:channel",
        label: "channel",
        secondary: "Notify everyone in this channel",
        slackToken: "<!channel>",
        isBroadcast: true,
      },
    ];
    for (const b of broadcasts) {
      if (!q || b.label.includes(q)) {
        options.push(b);
      }
    }
  }

  return options.slice(0, 12);
}

export interface MentionPopoverProps {
  options: MentionOption[];
  activeIndex: number;
  onHover: (idx: number) => void;
  onSelect: (option: MentionOption) => void;
}

export function MentionPopover({ options, activeIndex, onHover, onSelect }: MentionPopoverProps) {
  if (options.length === 0) return null;

  return (
    <div className="mention-popover" role="listbox" aria-label="Mention suggestions">
      {options.map((opt, idx) => {
        const active = idx === activeIndex;
        const statusGlyph = resolveSlackEmoji(opt.user?.statusEmoji);
        return (
          <button
            key={opt.id}
            type="button"
            role="option"
            aria-selected={active}
            className={`mention-row ${active ? "active" : ""}`}
            onMouseEnter={() => onHover(idx)}
            onMouseDown={(e) => {
              // Keep textarea focus intact while picking a mention.
              e.preventDefault();
              onSelect(opt);
            }}
          >
            {opt.isBroadcast ? (
              <span className="mention-broadcast-icon" aria-hidden="true">
                <UsersGroupIcon size={14} />
              </span>
            ) : (
              <Avatar
                name={opt.user?.displayName ?? opt.label}
                src={opt.user?.avatarDataUrl}
                size="sm"
              />
            )}

            <span className="mention-primary">{opt.label}</span>

            {!opt.isBroadcast && opt.user && (
              <span
                className={`dot ${opt.user.online ? "online" : "offline"}`}
                aria-hidden="true"
              />
            )}

            {statusGlyph && (
              <span className="status-emoji" aria-hidden="true">
                {statusGlyph}
              </span>
            )}

            <span className="mention-secondary">{opt.secondary}</span>

            {active && <kbd className="mention-enter-hint">Enter</kbd>}
          </button>
        );
      })}
    </div>
  );
}
