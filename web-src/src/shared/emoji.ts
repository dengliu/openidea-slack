export interface EmojiEntry {
  name: string;
  emoji: string;
  category: "frequently" | "smileys" | "gestures" | "objects" | "symbols";
  keywords: string[];
}

export const EMOJI_CATEGORIES: { id: EmojiEntry["category"]; label: string; icon: string }[] = [
  { id: "frequently", label: "Frequently Used", icon: "🕒" },
  { id: "smileys", label: "Smileys & People", icon: "😀" },
  { id: "gestures", label: "Gestures & Reactions", icon: "👍" },
  { id: "objects", label: "Work & Dev", icon: "💻" },
  { id: "symbols", label: "Symbols & Status", icon: "✅" },
];

export const EMOJI_CATALOG: EmojiEntry[] = [
  // Frequently Used / Quick Dev Reactions
  { name: "+1", emoji: "👍", category: "frequently", keywords: ["thumbsup", "yes", "approve", "lgtm", "like"] },
  { name: "eyes", emoji: "👀", category: "frequently", keywords: ["looking", "review", "watching", "see"] },
  { name: "white_check_mark", emoji: "✅", category: "frequently", keywords: ["done", "check", "approved", "complete"] },
  { name: "tada", emoji: "🎉", category: "frequently", keywords: ["party", "celebrate", "congrats", "ship"] },
  { name: "rocket", emoji: "🚀", category: "frequently", keywords: ["launch", "ship", "deploy", "fast"] },
  { name: "fire", emoji: "🔥", category: "frequently", keywords: ["lit", "hot", "awesome", "incident"] },
  { name: "heart", emoji: "❤️", category: "frequently", keywords: ["love", "thanks", "red"] },
  { name: "pray", emoji: "🙏", category: "frequently", keywords: ["thanks", "please", "grateful"] },
  { name: "raised_hands", emoji: "🙌", category: "frequently", keywords: ["hooray", "celebrate", "yay"] },
  { name: "100", emoji: "💯", category: "frequently", keywords: ["hundred", "agree", "perfect"] },
  { name: "thinking_face", emoji: "🤔", category: "frequently", keywords: ["hmm", "question", "think"] },
  { name: "joy", emoji: "😂", category: "frequently", keywords: ["laugh", "lol", "funny"] },
  { name: "sparkles", emoji: "✨", category: "frequently", keywords: ["clean", "magic", "shine", "new"] },
  { name: "clap", emoji: "👏", category: "frequently", keywords: ["applause", "bravo", "nice"] },
  { name: "wave", emoji: "👋", category: "frequently", keywords: ["hi", "hello", "hey", "bye"] },
  { name: "thumbsdown", emoji: "👎", category: "frequently", keywords: ["-1", "no", "disagree"] },

  // Smileys & People
  { name: "grinning", emoji: "😀", category: "smileys", keywords: ["happy", "smile"] },
  { name: "smile", emoji: "😄", category: "smileys", keywords: ["happy", "grin", "glad"] },
  { name: "slightly_smiling_face", emoji: "🙂", category: "smileys", keywords: ["smile", "ok"] },
  { name: "wink", emoji: "😉", category: "smileys", keywords: ["flirt", "joke"] },
  { name: "blush", emoji: "😊", category: "smileys", keywords: ["happy", "warm"] },
  { name: "sweat_smile", emoji: "😅", category: "smileys", keywords: ["phew", "nervous", "relief"] },
  { name: "rofl", emoji: "🤣", category: "smileys", keywords: ["laugh", "lmao"] },
  { name: "sunglasses", emoji: "😎", category: "smileys", keywords: ["cool", "deal"] },
  { name: "star_struck", emoji: "🤩", category: "smileys", keywords: ["wow", "amazing"] },
  { name: "partying_face", emoji: "🥳", category: "smileys", keywords: ["celebrate", "party"] },
  { name: "confused", emoji: "😕", category: "smileys", keywords: ["unsure", "puzzled"] },
  { name: "worried", emoji: "😟", category: "smileys", keywords: ["concerned"] },
  { name: "cry", emoji: "😢", category: "smileys", keywords: ["sad", "tear"] },
  { name: "sob", emoji: "😭", category: "smileys", keywords: ["cry", "sad"] },
  { name: "scream", emoji: "😱", category: "smileys", keywords: ["omg", "shock"] },
  { name: "mind_blown", emoji: "🤯", category: "smileys", keywords: ["exploding_head", "wow", "mind"] },
  { name: "grimacing", emoji: "😬", category: "smileys", keywords: ["awkward", "yikes"] },
  { name: "melting_face", emoji: "🫠", category: "smileys", keywords: ["melt", "awkward"] },
  { name: "saluting_face", emoji: "🫡", category: "smileys", keywords: ["salute", "roger", "ack"] },
  { name: "shushing_face", emoji: "🤫", category: "smileys", keywords: ["quiet", "secret"] },
  { name: "sleeping", emoji: "😴", category: "smileys", keywords: ["zzz", "sleep", "tired"] },
  { name: "face_with_thermometer", emoji: "🤒", category: "smileys", keywords: ["sick", "ill"] },
  { name: "robot_face", emoji: "🤖", category: "smileys", keywords: ["bot", "ai", "agent"] },
  { name: "brain", emoji: "🧠", category: "smileys", keywords: ["smart", "ai", "think"] },
  { name: "busts_in_silhouette", emoji: "👥", category: "smileys", keywords: ["team", "group", "users"] },

  // Gestures & Reactions
  { name: "ok_hand", emoji: "👌", category: "gestures", keywords: ["ok", "good", "nice"] },
  { name: "v", emoji: "✌️", category: "gestures", keywords: ["peace", "victory"] },
  { name: "crossed_fingers", emoji: "🤞", category: "gestures", keywords: ["luck", "hope"] },
  { name: "point_up", emoji: "☝️", category: "gestures", keywords: ["this", "above"] },
  { name: "point_right", emoji: "👉", category: "gestures", keywords: ["here", "next"] },
  { name: "muscle", emoji: "💪", category: "gestures", keywords: ["strong", "flex", "ship"] },
  { name: "handshake", emoji: "🤝", category: "gestures", keywords: ["deal", "agree", "partner"] },
  { name: "facepalm", emoji: "🤦", category: "gestures", keywords: ["oops", "doh"] },
  { name: "shrug", emoji: "🤷", category: "gestures", keywords: ["dunno", "idk"] },
  { name: "orange_heart", emoji: "🧡", category: "gestures", keywords: ["heart", "orange"] },
  { name: "blue_heart", emoji: "💙", category: "gestures", keywords: ["heart", "blue"] },
  { name: "green_heart", emoji: "💚", category: "gestures", keywords: ["heart", "green"] },
  { name: "purple_heart", emoji: "💜", category: "gestures", keywords: ["heart", "purple"] },

  // Work, Objects & Dev
  { name: "computer", emoji: "💻", category: "objects", keywords: ["laptop", "code", "dev", "work"] },
  { name: "desktop_computer", emoji: "🖥️", category: "objects", keywords: ["monitor", "screen"] },
  { name: "keyboard", emoji: "⌨️", category: "objects", keywords: ["type", "code"] },
  { name: "wrench", emoji: "🔧", category: "objects", keywords: ["fix", "tool", "config"] },
  { name: "hammer_and_wrench", emoji: "🛠️", category: "objects", keywords: ["build", "fix", "tools"] },
  { name: "gear", emoji: "⚙️", category: "objects", keywords: ["settings", "config"] },
  { name: "bug", emoji: "🐛", category: "objects", keywords: ["issue", "defect", "debug"] },
  { name: "mag", emoji: "🔍", category: "objects", keywords: ["search", "investigate", "inspect"] },
  { name: "bulb", emoji: "💡", category: "objects", keywords: ["idea", "tip", "insight"] },
  { name: "memo", emoji: "📝", category: "objects", keywords: ["note", "doc", "write"] },
  { name: "books", emoji: "📚", category: "objects", keywords: ["docs", "read", "library"] },
  { name: "bookmark", emoji: "🔖", category: "objects", keywords: ["save", "mark"] },
  { name: "pushpin", emoji: "📌", category: "objects", keywords: ["pin", "important"] },
  { name: "paperclip", emoji: "📎", category: "objects", keywords: ["attach", "file"] },
  { name: "link", emoji: "🔗", category: "objects", keywords: ["url", "chain"] },
  { name: "chart_with_upwards_trend", emoji: "📈", category: "objects", keywords: ["metrics", "growth", "graph"] },
  { name: "bar_chart", emoji: "📊", category: "objects", keywords: ["stats", "data", "dashboard"] },
  { name: "package", emoji: "📦", category: "objects", keywords: ["release", "build", "box"] },
  { name: "ship", emoji: "🚢", category: "objects", keywords: ["deploy", "release", "shipit"] },
  { name: "lock", emoji: "🔒", category: "objects", keywords: ["secure", "private", "auth"] },
  { name: "key", emoji: "🔑", category: "objects", keywords: ["secret", "token", "access"] },
  { name: "shield", emoji: "🛡️", category: "objects", keywords: ["security", "protect"] },
  { name: "trophy", emoji: "🏆", category: "objects", keywords: ["win", "award", "best"] },
  { name: "dart", emoji: "🎯", category: "objects", keywords: ["target", "goal", "bullseye"] },
  { name: "coffee", emoji: "☕", category: "objects", keywords: ["break", "morning", "cafe"] },
  { name: "pizza", emoji: "🍕", category: "objects", keywords: ["food", "lunch"] },
  { name: "headphones", emoji: "🎧", category: "objects", keywords: ["focus", "music", "audio"] },
  { name: "calendar", emoji: "📅", category: "objects", keywords: ["meeting", "schedule", "date"] },
  { name: "speech_balloon", emoji: "💬", category: "objects", keywords: ["chat", "comment", "meeting"] },
  { name: "house_with_garden", emoji: "🏡", category: "objects", keywords: ["wfh", "home", "remote"] },
  { name: "palm_tree", emoji: "🌴", category: "objects", keywords: ["ooo", "pto", "vacation"] },
  { name: "airplane", emoji: "✈️", category: "objects", keywords: ["travel", "flight", "ooo"] },

  // Symbols & Status
  { name: "heavy_check_mark", emoji: "✔️", category: "symbols", keywords: ["check", "ok"] },
  { name: "ballot_box_with_check", emoji: "☑️", category: "symbols", keywords: ["checkbox", "task"] },
  { name: "x", emoji: "❌", category: "symbols", keywords: ["no", "fail", "error", "cancel"] },
  { name: "warning", emoji: "⚠️", category: "symbols", keywords: ["alert", "caution", "warn"] },
  { name: "rotating_light", emoji: "🚨", category: "symbols", keywords: ["sev", "incident", "alert", "siren"] },
  { name: "no_entry", emoji: "⛔", category: "symbols", keywords: ["blocked", "busy", "dnd"] },
  { name: "no_entry_sign", emoji: "🚫", category: "symbols", keywords: ["prohibited", "no"] },
  { name: "construction", emoji: "🚧", category: "symbols", keywords: ["wip", "blocked", "work"] },
  { name: "zap", emoji: "⚡", category: "symbols", keywords: ["fast", "perf", "power"] },
  { name: "star", emoji: "⭐", category: "symbols", keywords: ["favorite", "star"] },
  { name: "star2", emoji: "🌟", category: "symbols", keywords: ["glow", "star"] },
  { name: "hourglass_flowing_sand", emoji: "⏳", category: "symbols", keywords: ["wait", "loading", "pending"] },
  { name: "stopwatch", emoji: "⏱️", category: "symbols", keywords: ["latency", "time", "benchmark"] },
  { name: "alarm_clock", emoji: "⏰", category: "symbols", keywords: ["reminder", "time"] },
  { name: "bell", emoji: "🔔", category: "symbols", keywords: ["notify", "ping"] },
  { name: "loudspeaker", emoji: "📢", category: "symbols", keywords: ["announce", "broadcast"] },
  { name: "zzz", emoji: "💤", category: "symbols", keywords: ["snooze", "away", "sleep"] },
  { name: "large_green_circle", emoji: "🟢", category: "symbols", keywords: ["green", "ok", "online", "healthy"] },
  { name: "large_yellow_circle", emoji: "🟡", category: "symbols", keywords: ["yellow", "degraded", "warn"] },
  { name: "red_circle", emoji: "🔴", category: "symbols", keywords: ["red", "down", "error", "live"] },
  { name: "large_blue_circle", emoji: "🔵", category: "symbols", keywords: ["blue", "info"] },
  { name: "globe_with_meridians", emoji: "🌐", category: "symbols", keywords: ["web", "external", "global"] },
];

const SLACK_EMOJI_MAP: Record<string, string> = (() => {
  const map: Record<string, string> = {
    thumbsup: "👍",
    "-1": "👎",
    party_popper: "🎉",
    folded_hands: "🙏",
    thought_balloon: "💭",
    stop_sign: "🛑",
    beach_with_umbrella: "🏖️",
    airplane_departure: "🛫",
    date: "📅",
    spiral_calendar_pad: "🗓️",
    house: "🏠",
    office: "🏢",
    laptop: "💻",
    bus: "🚌",
    car: "🚗",
    train: "🚆",
    bike: "🚲",
    thermometer: "🌡️",
    pill: "💊",
    tea: "🍵",
    fork_and_knife: "🍴",
    sandwich: "🥪",
    bento: "🍱",
    moon: "🌙",
    crescent_moon: "🌙",
    sun_with_face: "🌞",
    sunny: "☀️",
    no_bell: "🔕",
    mute: "🔇",
    mega: "📣",
    book: "📖",
    hourglass: "⌛",
    clock: "🕒",
    telephone_receiver: "📞",
    phone: "☎️",
    video_camera: "📹",
    studio_microphone: "🎙️",
    microphone: "🎤",
    camera: "📷",
    bust_in_silhouette: "👤",
    medal: "🏅",
    earth_americas: "🌎",
    hammer: "🔨",
    white_circle: "⚪",
    exploding_head: "🤯",
    in_a_meeting: "📅",
    out_of_office: "🌴",
    ooo: "🌴",
    pto: "🌴",
    wfh: "🏡",
    sick: "🤒",
    lunch: "🍴",
    focus: "🎧",
    busy: "⛔",
  };
  for (const entry of EMOJI_CATALOG) {
    map[entry.name] = entry.emoji;
  }
  return map;
})();

/**
 * Converts a Slack emoji shortcode (like `:speech_balloon:` or `thumbsup::skin-tone-3`)
 * into a displayable Unicode emoji, or null if unknown.
 */
export function resolveSlackEmoji(raw?: string | null): string | null {
  if (!raw) return null;
  const trimmed = raw.trim();
  if (!trimmed) return null;
  if (/[^\x00-\x7F]/.test(trimmed)) return trimmed;
  const stripped = trimmed.replace(/^:+|:+$/g, "").split("::")[0]?.toLowerCase() ?? "";
  if (!stripped) return null;
  return SLACK_EMOJI_MAP[stripped] ?? null;
}

export function formatReactionEmoji(name: string): string {
  return resolveSlackEmoji(name) ?? `:${name}:`;
}

export function searchEmojis(query: string, limit = 40): EmojiEntry[] {
  const q = query.trim().toLowerCase().replace(/^:+|:+$/g, "");
  if (!q) return EMOJI_CATALOG.slice(0, limit);
  const scored: { entry: EmojiEntry; score: number }[] = [];
  for (const entry of EMOJI_CATALOG) {
    if (entry.name === q) {
      scored.push({ entry, score: 100 });
    } else if (entry.name.startsWith(q)) {
      scored.push({ entry, score: 80 });
    } else if (entry.name.includes(q)) {
      scored.push({ entry, score: 60 });
    } else if (entry.keywords.some((k) => k.startsWith(q))) {
      scored.push({ entry, score: 50 });
    } else if (entry.keywords.some((k) => k.includes(q))) {
      scored.push({ entry, score: 30 });
    }
  }
  scored.sort((a, b) => b.score - a.score || a.entry.name.localeCompare(b.entry.name));
  return scored.slice(0, limit).map((s) => s.entry);
}
