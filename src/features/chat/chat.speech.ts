/** UI speech activity mirrored from `speech:state` (not a Rust wire type). */
export type SpeechUiState =
  | "idle"
  | "listening"
  | "processing"
  | "speaking"
  | "unavailable";

/** User-facing copy for speech errors; typed chat remains the fallback. */
export function formatSpeechError(code: string, message: string): string {
  switch (code) {
    case "mic_denied":
      return "Microphone access was denied. Allow the mic in OS privacy settings, or type your message instead.";
    case "model_missing":
      return "Speech models could not be downloaded or are incomplete. Check your network and try Mic or Speak replies again, or type your message instead.";
    case "unavailable":
      return "Voice is not available on this device. You can keep typing.";
    case "engine":
      return message.trim().length > 0
        ? `${message.trim()} You can keep typing.`
        : "Speech failed. You can keep typing.";
    default:
      return message.trim().length > 0
        ? message.trim()
        : "Speech failed. You can keep typing.";
  }
}

export function speechStatusLabel(state: SpeechUiState): string | null {
  switch (state) {
    case "listening":
      return "Listening — speak your goal. Press Mic again to send, or Cancel to discard.";
    case "processing":
      return "Processing what you said…";
    case "speaking":
      return "Speaking reply…";
    default:
      return null;
  }
}

const FENCE_PATTERN = /^(```|~~~)([^\n]*)\r?\n?([\s\S]*?)\1/gm;

function shouldOmitFencedLanguage(info: string): boolean {
  const lang = info.trim().split(/\s+/)[0]?.toLowerCase() ?? "";
  if (!lang) {
    return false;
  }
  return lang !== "markdown" && lang !== "md";
}

/** Unwrap or omit fenced blocks; untagged / markdown|md bodies are kept for speech. */
function rewriteFencedBlocks(text: string): string {
  return text.replace(FENCE_PATTERN, (_full, _ticks, info: string, body: string) => {
    if (shouldOmitFencedLanguage(info)) {
      return " ";
    }
    return body;
  });
}

/**
 * Normalize markdown-ish model text for TTS so markers are not spoken.
 * Does not strip path separators; stored/displayed chat content is unchanged.
 */
export function toSpeakableText(raw: string): string {
  // Two passes: unwrap may expose nested fences from markdown-tagged bodies.
  let text = rewriteFencedBlocks(raw);
  text = rewriteFencedBlocks(text);

  // Images then links: speak label/alt only.
  text = text.replace(/!\[([^\]]*)\]\([^)]*\)/g, "$1");
  text = text.replace(/\[([^\]]+)\]\([^)]*\)/g, "$1");

  // Inline code: keep content, drop backticks.
  text = text.replace(/`([^`]+)`/g, "$1");

  // Headings: drop leading/trailing # runs (closed ATX).
  text = text.replace(/^#{1,6}\s+/gm, "");
  text = text.replace(/\s+#{1,6}\s*$/gm, "");

  // Horizontal rules → blank line (merged below as a single pause).
  text = text.replace(/^[ \t]*(?:-{3,}|\*{3,}|_{3,})[ \t]*$/gm, "");

  // Bold / italic wrappers (order: double markers before single).
  text = text.replace(/\*\*([^*]+)\*\*/g, "$1");
  text = text.replace(/__([^_]+)__/g, "$1");
  text = text.replace(/\*([^*\n]+)\*/g, "$1");
  text = text.replace(/_([^_\n]+)_/g, "$1");

  // Strikethrough.
  text = text.replace(/~~([^~]+)~~/g, "$1");

  // List markers at line start.
  text = text.replace(/^[ \t]*[-*+]\s+/gm, "");
  text = text.replace(/^[ \t]*\d+\.\s+/gm, "");

  // Blockquote markers.
  text = text.replace(/^[ \t]*>\s?/gm, "");

  // Join non-empty lines with one pause. Skip blank/space-only lines so
  // `Header\n  \nBody` cannot become `Header. . Body`.
  // Kokoro/sherpa pauses on `.` `!` `?` `;` (and `:` as clause).
  const lines = text
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter((line) => line.length > 0);

  let joined = "";
  for (const line of lines) {
    if (!joined) {
      joined = line;
      continue;
    }
    if (/[.!?:;]$/u.test(joined)) {
      joined += ` ${line}`;
    } else {
      joined += `. ${line}`;
    }
  }

  return joined.replace(/[ \t\f\v]+/g, " ").trim();
}
