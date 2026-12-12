import { useMemo, useState } from "react";
import {
  EMOJI_CATALOG,
  EMOJI_CATEGORIES,
  searchEmojis,
  type EmojiEntry,
} from "../shared/emoji";
import { SearchIcon } from "../shared/icons";

export interface EmojiPickerProps {
  onSelect: (entry: EmojiEntry) => void;
  title?: string;
}

export function EmojiPicker({ onSelect, title = "Emoji picker" }: EmojiPickerProps) {
  const [query, setQuery] = useState("");
  const [category, setCategory] = useState<EmojiEntry["category"]>("frequently");

  const entries = useMemo(() => {
    if (query.trim()) {
      return searchEmojis(query, 64);
    }
    return EMOJI_CATALOG.filter((e) => e.category === category);
  }, [query, category]);

  return (
    <div className="emoji-picker" role="dialog" aria-label={title}>
      <div className="emoji-search-wrap">
        <SearchIcon size={12} />
        <input
          type="search"
          className="emoji-search"
          placeholder="Search emoji…"
          aria-label="Search emoji"
          autoComplete="off"
          autoCorrect="off"
          autoCapitalize="off"
          spellCheck={false}
          value={query}
          autoFocus
          onChange={(e) => setQuery(e.target.value)}
        />
      </div>

      {!query.trim() && (
        <div className="emoji-tabs" role="tablist" aria-label="Emoji categories">
          {EMOJI_CATEGORIES.map((cat) => (
            <button
              key={cat.id}
              type="button"
              role="tab"
              aria-selected={category === cat.id}
              className={`emoji-tab ${category === cat.id ? "active" : ""}`}
              title={cat.label}
              onClick={() => setCategory(cat.id)}
            >
              <span>{cat.icon}</span>
            </button>
          ))}
        </div>
      )}

      <div className="emoji-grid" role="listbox" aria-label="Emojis">
        {entries.length === 0 ? (
          <div className="emoji-empty">No matching emojis</div>
        ) : (
          entries.map((entry) => (
            <button
              key={`${entry.category}:${entry.name}`}
              type="button"
              className="emoji-cell"
              role="option"
              aria-label={`:${entry.name}:`}
              title={`:${entry.name}:`}
              onClick={() => onSelect(entry)}
            >
              {entry.emoji}
            </button>
          ))
        )}
      </div>
    </div>
  );
}
