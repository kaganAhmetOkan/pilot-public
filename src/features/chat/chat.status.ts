import type { TaskOutcome, TaskStopReason } from "../../shared/contracts";

function errorStopLabel(code: string): string {
  switch (code) {
    case "limit_turns":
      return "Stopped: turn limit";
    case "limit_duration":
      return "Stopped: time limit";
    case "terminal_failure":
      return "Stopped: failure budget";
    case "cancelled":
      return "Cancelled";
    case "paused":
      return "Paused";
    case "empty":
      return "Stopped: empty response";
    case "unavailable":
      return "Stopped: runtime unavailable";
    case "model":
      return "Stopped: model error";
    default:
      return `Stopped: ${code}`;
  }
}

function stopReasonLabel(reason: TaskStopReason): string {
  return reason === "partial" ? "Partial" : "Completed";
}

/**
 * One-line app-owned status from chat:done / chat:error.
 * Omits noise for text-only successful replies (no tools, completed).
 */
export function formatRunStatus(options: {
  outcome?: TaskOutcome | null;
  stopReason?: TaskStopReason;
  errorCode?: string;
}): string | undefined {
  const { outcome, stopReason, errorCode } = options;
  const toolsUsed = outcome
    ? outcome.toolsSucceeded + outcome.toolsFailed
    : 0;
  const isAbnormalStop = errorCode !== undefined && errorCode.length > 0;

  if (toolsUsed === 0 && !isAbnormalStop) {
    return undefined;
  }

  const parts: string[] = [];
  if (outcome) {
    parts.push(`${outcome.toolsSucceeded} ok`);
    parts.push(`${outcome.toolsFailed} failed`);
    parts.push(
      `${outcome.modelTurns} turn${outcome.modelTurns === 1 ? "" : "s"}`,
    );
  }

  if (errorCode) {
    parts.push(errorStopLabel(errorCode));
  } else if (stopReason) {
    parts.push(stopReasonLabel(stopReason));
  }

  return parts.length > 0 ? parts.join(" · ") : undefined;
}
