/** UI message role (conversation transcript; excludes system/tool wire roles). */
export type MessageRole = "user" | "assistant";

export type MessageStatus = "streaming" | "complete" | "error" | "cancelled";

export type ApprovalState = "pending" | "allowed" | "denied";

export type MessageApproval = {
  approvalId: string;
  prompt: string;
  state: ApprovalState;
};

export type ToolActivity = {
  id: string;
  toolId: string;
  success: boolean;
  summary: string;
  path?: string;
};

/** Frontend conversation view-model — not a Rust wire type. */
export type ChatMessage = {
  id: string;
  role: MessageRole;
  content: string;
  status: MessageStatus;
  approval?: MessageApproval;
  toolActivity?: ToolActivity[];
  /** App-owned one-line summary from chat:done / chat:error outcome. */
  runStatus?: string;
  errorMessage?: string;
};
