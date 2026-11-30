// Shared site facts. Keep in step with the latest GitHub release notes.
export const VERSION = "0.3.1";
// Pre-releases are skipped by /releases/latest, so link the exact tag.
export const DOWNLOAD_URL = `https://github.com/vincentwesley/editelier/releases/tag/v${VERSION}`;

/** The built-in looks, names and lines as the app shows them (crates/editelier-core/looks/*.json). */
export const LOOKS: { id: string; name: string; line: string }[] = [
  { id: "sunlit-film", name: "Sunlit Film", line: "Bright retro film, blown sun, hot reds." },
  { id: "quiet-street", name: "Quiet Street", line: "Muted, cool and soft, with autumn accents." },
  { id: "blue-hour-room", name: "Blue Hour Room", line: "Moody night interior in teal light." },
  { id: "warm-close-up", name: "Warm Close-up", line: "Soft golden skin against a cool fill." },
  { id: "clean-pop", name: "Clean Pop", line: "Crisp, bright and colourful, with natural skin." },
  { id: "golden-hour", name: "Golden Hour", line: "Warm sunset glow." },
  { id: "teal-and-ember", name: "Teal & Ember", line: "Classic warm-cool separation, kept restrained." },
  { id: "faded-memory", name: "Faded Memory", line: "Matte pastel, like a nostalgic print." },
  { id: "print-classic", name: "Print Classic", line: "Rich and dense, with deep shadows." },
  { id: "neon-night", name: "Neon Night", line: "City night in cyan and magenta light." },
  { id: "silver", name: "Silver", line: "Punchy black and white." },
  { id: "natural", name: "Natural", line: "Just fixed: balanced, true colour." },
];
