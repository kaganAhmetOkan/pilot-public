import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import type {
  ChatCancelRequest,
  ChatChunkEvent,
  ChatDoneEvent,
  ChatErrorEvent,
  ChatSendRequest,
  ConversationSnapshot,
  PermissionAskEvent,
  PermissionRespondRequest,
  ReplaceConversationRequest,
  ToolExecutedEvent,
} from "../../shared/contracts";

const EVENT_CHUNK = "chat:chunk";
const EVENT_DONE = "chat:done";
const EVENT_ERROR = "chat:error";
const EVENT_PERMISSION_ASK = "permission:ask";
const EVENT_TOOL_EXECUTED = "tool:executed";

export async function chatSend(request: ChatSendRequest): Promise<void> {
  await invoke("chat_send", { request });
}

export async function chatCancel(request: ChatCancelRequest): Promise<void> {
  await invoke("chat_cancel", { request });
}

/** Configured default inference model (from env / `.env` / built-in default). */
export async function chatGetModel(): Promise<string> {
  return invoke<string>("chat_get_model");
}

export async function conversationGet(): Promise<ConversationSnapshot> {
  return invoke<ConversationSnapshot>("conversation_get");
}

export async function conversationReplace(
  request: ReplaceConversationRequest,
): Promise<ConversationSnapshot> {
  return invoke<ConversationSnapshot>("conversation_replace", { request });
}

export async function conversationClear(): Promise<void> {
  await invoke("conversation_clear");
}

export async function permissionsRespond(
  request: PermissionRespondRequest,
): Promise<void> {
  await invoke("permissions_respond", { request });
}

export type ChatEventHandlers = {
  onChunk: (event: ChatChunkEvent) => void;
  onDone: (event: ChatDoneEvent) => void;
  onError: (event: ChatErrorEvent) => void;
  onPermissionAsk?: (event: PermissionAskEvent) => void;
  onToolExecuted?: (event: ToolExecutedEvent) => void;
};

export async function subscribeChatEvents(
  handlers: ChatEventHandlers,
): Promise<UnlistenFn> {
  const unlisteners = await Promise.all([
    listen<ChatChunkEvent>(EVENT_CHUNK, (event) => {
      handlers.onChunk(event.payload);
    }),
    listen<ChatDoneEvent>(EVENT_DONE, (event) => {
      handlers.onDone(event.payload);
    }),
    listen<ChatErrorEvent>(EVENT_ERROR, (event) => {
      handlers.onError(event.payload);
    }),
    listen<PermissionAskEvent>(EVENT_PERMISSION_ASK, (event) => {
      handlers.onPermissionAsk?.(event.payload);
    }),
    listen<ToolExecutedEvent>(EVENT_TOOL_EXECUTED, (event) => {
      handlers.onToolExecuted?.(event.payload);
    }),
  ]);

  return () => {
    for (const unlisten of unlisteners) {
      unlisten();
    }
  };
}
