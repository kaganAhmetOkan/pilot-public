import { useCallback, useEffect, useRef, useState } from "react";

import type { HistoryMessage, StoredMessage } from "../../shared/contracts";
import {
  chatCancel,
  chatSend,
  conversationClear,
  conversationGet,
  conversationReplace,
  permissionsRespond,
  subscribeChatEvents,
} from "./chat.services";
import {
  formatSpeechError,
  toSpeakableText,
  type SpeechUiState,
} from "./chat.speech";
import { formatRunStatus } from "./chat.status";
import type { ApprovalState, ChatMessage, MessageRole } from "./chat.types";
import {
  speechListenAvailable,
  speechListenStart,
  speechListenStop,
  speechSpeak,
  speechStop,
  speechWarm,
  subscribeSpeechEvents,
} from "./speech.services";

const SPEECH_ERROR_DISMISS_MS = 10_000;

function createId(): string {
  return crypto.randomUUID();
}

function toHistory(messages: ChatMessage[]): HistoryMessage[] {
  return messages
    .filter(
      (message) =>
        message.status === "complete" || message.status === "streaming",
    )
    .filter((message) => message.content.length > 0 || message.role === "user")
    .map((message) => ({
      role: message.role,
      content: message.content,
    }));
}

function toStoredMessages(messages: ChatMessage[]): StoredMessage[] {
  return messages
    .filter(
      (message) =>
        message.status === "complete" ||
        (message.status === "error" && message.content.length > 0) ||
        (message.status === "cancelled" && message.content.length > 0),
    )
    .filter((message) => message.content.length > 0 || message.role === "user")
    .map((message) => ({
      id: message.id,
      role: message.role,
      content: message.content,
    }));
}

function fromStoredMessages(messages: StoredMessage[]): ChatMessage[] {
  return messages.map((message) => ({
    id: message.id,
    role: (message.role === "assistant" ? "assistant" : "user") as MessageRole,
    content: message.content,
    status: "complete",
  }));
}

function persistConversation(messages: ChatMessage[]): void {
  const stored = toStoredMessages(messages);
  void conversationReplace({ messages: stored }).catch((error: unknown) => {
    console.error("Failed to persist conversation", error);
  });
}

export function useConversation() {
  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [isStreaming, setIsStreaming] = useState(false);
  const [isHydrating, setIsHydrating] = useState(true);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [speakReplies, setSpeakRepliesState] = useState(false);
  const [speechError, setSpeechError] = useState<string | null>(null);
  const [speechUiState, setSpeechUiState] = useState<SpeechUiState>("idle");
  const [draft, setDraft] = useState("");
  const [listenAvailable, setListenAvailable] = useState(false);
  const isListening = speechUiState === "listening";
  const isProcessing = speechUiState === "processing";
  const isSpeaking = speechUiState === "speaking";
  const voiceCapture = isListening || isProcessing;
  const activeRequestIdRef = useRef<string | null>(null);
  const activeAssistantIdRef = useRef<string | null>(null);
  const streamingTextRef = useRef("");
  /** Set true when the current request came from voice. */
  const voiceOriginatedRef = useRef(false);
  const speakRepliesRef = useRef(speakReplies);
  speakRepliesRef.current = speakReplies;
  const sendVoiceRef = useRef<(text: string) => void>(() => {});
  const messagesRef = useRef<ChatMessage[]>(messages);
  messagesRef.current = messages;

  function shouldSpeak(): boolean {
    return speakRepliesRef.current || voiceOriginatedRef.current;
  }

  function speakText(text: string): void {
    const speakable = toSpeakableText(text.trim());
    console.log("speakable:\n", speakable);
    if (!speakable) {
      return;
    }
    setSpeechError(null);
    void speechSpeak({ text: speakable }).catch((error: unknown) => {
      const message =
        error instanceof Error ? error.message : "Failed to speak.";
      setSpeechError(message);
      console.error("Failed to speak", error);
    });
  }

  const setSpeakReplies = useCallback((enabled: boolean) => {
    setSpeakRepliesState(enabled);
    if (enabled) {
      void speechWarm().catch(() => {
        // Non-fatal; typed chat remains usable if warm/download fails.
      });
    }
  }, []);

  useEffect(() => {
    let cancelled = false;
    void conversationGet()
      .then((snapshot) => {
        if (cancelled) {
          return;
        }
        setMessages(fromStoredMessages(snapshot.messages));
        setLoadError(null);
      })
      .catch((error: unknown) => {
        if (cancelled) {
          return;
        }
        const message =
          error instanceof Error
            ? error.message
            : "Failed to load conversation history.";
        setLoadError(message);
        console.error("Failed to load conversation", error);
      })
      .finally(() => {
        if (!cancelled) {
          setIsHydrating(false);
        }
      });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    void speechListenAvailable()
      .then((available) => {
        if (!cancelled) {
          setListenAvailable(available);
        }
      })
      .catch(() => {
        if (!cancelled) {
          setListenAvailable(false);
        }
      });
    return () => {
      cancelled = true;
    };
  }, []);

  useEffect(() => {
    let disposed = false;
    let unlistenChat: (() => void) | undefined;
    let unlistenSpeech: (() => void) | undefined;

    void subscribeSpeechEvents({
      onState: (event) => {
        setSpeechUiState(event.state);
      },
      onError: (event) => {
        setSpeechError(formatSpeechError(event.code, event.message));
        setSpeechUiState((prev) =>
          prev === "unavailable" ? prev : "idle",
        );
      },
      onPartial: (event) => {
        setDraft(event.text);
      },
      onFinal: (event) => {
        setSpeechUiState((prev) =>
          prev === "listening" || prev === "processing" ? "idle" : prev,
        );
        const text = event.text.trim();
        setDraft("");
        if (!text) {
          return;
        }
        sendVoiceRef.current(text);
      },
    })
      .then((unsubscribe) => {
        if (disposed) {
          unsubscribe();
          return;
        }
        unlistenSpeech = unsubscribe;
      })
      .catch((error: unknown) => {
        console.error("Failed to subscribe to speech events", error);
      });

    void subscribeChatEvents({
      onChunk: (event) => {
        if (event.requestId !== activeRequestIdRef.current) {
          return;
        }

        const assistantId = activeAssistantIdRef.current;
        if (!assistantId) {
          return;
        }

        streamingTextRef.current += event.text;

        setMessages((prev) =>
          prev.map((message) =>
            message.id === assistantId
              ? {
                  ...message,
                  content: message.content + event.text,
                  status: "streaming",
                  approval:
                    message.approval?.state === "pending"
                      ? message.approval
                      : undefined,
                }
              : message,
          ),
        );
      },
      onDone: (event) => {
        if (event.requestId !== activeRequestIdRef.current) {
          return;
        }

        const assistantId = activeAssistantIdRef.current;
        const closing = streamingTextRef.current;
        const speakClosing = shouldSpeak();
        if (assistantId) {
          const runStatus = formatRunStatus({
            outcome: event.outcome,
            stopReason: event.stopReason,
          });
          setMessages((prev) => {
            const next = prev.map((message) =>
              message.id === assistantId
                ? { ...message, status: "complete" as const, runStatus }
                : message,
            );
            persistConversation(next);
            return next;
          });
        }

        activeRequestIdRef.current = null;
        activeAssistantIdRef.current = null;
        streamingTextRef.current = "";
        voiceOriginatedRef.current = false;
        setIsStreaming(false);

        if (speakClosing) {
          speakText(closing);
        }
      },
      onError: (event) => {
        if (event.requestId !== activeRequestIdRef.current) {
          return;
        }

        const assistantId = activeAssistantIdRef.current;
        const cancelled = event.code === "cancelled";
        const paused = event.code === "paused";
        const runStatus = formatRunStatus({
          outcome: event.outcome,
          errorCode: event.code,
        });

        if (assistantId) {
          setMessages((prev) => {
            const next = prev.map((message) => {
              if (message.id !== assistantId) {
                return message;
              }

              if (cancelled || paused) {
                return {
                  ...message,
                  status: message.content
                    ? ("complete" as const)
                    : ("cancelled" as const),
                  errorMessage: message.content
                    ? undefined
                    : paused
                      ? "Task paused."
                      : "Response cancelled.",
                  runStatus,
                  approval: undefined,
                };
              }

              return {
                ...message,
                status: "error" as const,
                errorMessage: event.message,
                runStatus,
                approval: undefined,
              };
            });
            persistConversation(next);
            return next;
          });
        }

        activeRequestIdRef.current = null;
        activeAssistantIdRef.current = null;
        streamingTextRef.current = "";
        voiceOriginatedRef.current = false;
        setIsStreaming(false);
        void speechStop().catch(() => {
          // Non-fatal; typed chat remains usable.
        });
      },
      onPermissionAsk: (event) => {
        if (event.requestId !== activeRequestIdRef.current) {
          return;
        }

        const assistantId = activeAssistantIdRef.current;
        if (!assistantId) {
          return;
        }

        if (shouldSpeak()) {
          speakText(event.prompt);
        }

        setMessages((prev) =>
          prev.map((message) =>
            message.id === assistantId
              ? {
                  ...message,
                  status: "streaming",
                  approval: {
                    approvalId: event.approvalId,
                    prompt: event.prompt,
                    state: "pending",
                  },
                }
              : message,
          ),
        );
      },
      onToolExecuted: (event) => {
        if (event.requestId !== activeRequestIdRef.current) {
          return;
        }

        const assistantId = activeAssistantIdRef.current;
        if (!assistantId) {
          return;
        }

        setMessages((prev) =>
          prev.map((message) => {
            if (message.id !== assistantId) {
              return message;
            }

            const activity = {
              id: createId(),
              toolId: event.toolId,
              success: event.success,
              summary: event.summary,
              path: event.path ?? undefined,
            };

            return {
              ...message,
              toolActivity: [...(message.toolActivity ?? []), activity],
            };
          }),
        );
      },
    })
      .then((unsubscribe) => {
        if (disposed) {
          unsubscribe();
          return;
        }
        unlistenChat = unsubscribe;
      })
      .catch((error: unknown) => {
        console.error("Failed to subscribe to chat events", error);
      });

    return () => {
      disposed = true;
      unlistenChat?.();
      unlistenSpeech?.();
    };
  }, []);

  useEffect(() => {
    if (!speechError) {
      return;
    }
    const timer = window.setTimeout(() => {
      setSpeechError(null);
    }, SPEECH_ERROR_DISMISS_MS);
    return () => {
      window.clearTimeout(timer);
    };
  }, [speechError]);

  const sendMessage = useCallback(
    async (rawText: string, options?: { fromVoice?: boolean }) => {
      const text = rawText.trim();
      // Voice finals fire while capture UI state is still active; typed sends stay blocked.
      if (
        !text ||
        isStreaming ||
        isHydrating ||
        (!options?.fromVoice && voiceCapture)
      ) {
        return;
      }

      if (options?.fromVoice) {
        voiceOriginatedRef.current = true;
      }

      const requestId = createId();
      const assistantId = createId();

      const userMessage: ChatMessage = {
        id: createId(),
        role: "user",
        content: text,
        status: "complete",
      };

      const assistantMessage: ChatMessage = {
        id: assistantId,
        role: "assistant",
        content: "",
        status: "streaming",
      };

      const history = [
        ...toHistory(messages),
        { role: "user" as const, content: text },
      ];

      activeRequestIdRef.current = requestId;
      activeAssistantIdRef.current = assistantId;
      streamingTextRef.current = "";
      setDraft("");
      setIsStreaming(true);
      setMessages((prev) => [...prev, userMessage, assistantMessage]);
      void speechStop().catch(() => {
        // Ignore; starting a new turn should not fail on TTS stop.
      });

      try {
        await chatSend({
          requestId,
          messages: history,
        });
      } catch (error) {
        const message =
          error instanceof Error
            ? error.message
            : "Failed to start inference.";

        setMessages((prev) => {
          const next = prev.map((entry) =>
            entry.id === assistantId
              ? {
                  ...entry,
                  status: "error" as const,
                  errorMessage: message,
                }
              : entry,
          );
          persistConversation(next);
          return next;
        });
        activeRequestIdRef.current = null;
        activeAssistantIdRef.current = null;
        voiceOriginatedRef.current = false;
        setIsStreaming(false);
      }
    },
    [isStreaming, isHydrating, voiceCapture, messages],
  );

  sendVoiceRef.current = (text: string) => {
    void sendMessage(text, { fromVoice: true });
  };

  const toggleListen = useCallback(async () => {
    if (isStreaming || isHydrating || isProcessing) {
      return;
    }

    if (isListening) {
      try {
        await speechListenStop({ commit: true });
      } catch (error: unknown) {
        const message =
          error instanceof Error ? error.message : "Failed to stop listening.";
        setSpeechError(formatSpeechError("engine", message));
        setSpeechUiState("idle");
      }
      return;
    }

    if (!listenAvailable) {
      setSpeechError(formatSpeechError("unavailable", ""));
      return;
    }

    setSpeechError(null);
    setDraft("");
    // Prefetch TTS in parallel; voice-originated turns auto-speak the closing.
    void speechWarm().catch(() => {
      // Non-fatal; listen and typed chat remain usable.
    });
    try {
      // New mic press barge-in stops TTS on the backend via begin_listen.
      await speechListenStart();
    } catch (error: unknown) {
      const message =
        error instanceof Error ? error.message : "Failed to start listening.";
      setSpeechError(formatSpeechError("engine", message));
      setSpeechUiState("idle");
    }
  }, [isStreaming, isHydrating, isListening, isProcessing, listenAvailable]);

  const cancelListen = useCallback(async () => {
    if (!isListening && !isProcessing) {
      return;
    }
    try {
      await speechListenStop({ commit: false });
    } catch (error: unknown) {
      console.error("Failed to cancel listening", error);
    }
    setDraft("");
    setSpeechUiState("idle");
  }, [isListening, isProcessing]);

  const cancelSpeaking = useCallback(async () => {
    try {
      await speechStop();
    } catch (error: unknown) {
      console.error("Failed to stop speech", error);
    }
    setSpeechUiState((prev) => (prev === "speaking" ? "idle" : prev));
  }, []);

  const cancelStreaming = useCallback(async () => {
    const requestId = activeRequestIdRef.current;
    void speechStop().catch(() => {
      // Non-fatal barge-in stop.
    });
    setSpeechUiState((prev) => (prev === "speaking" ? "idle" : prev));

    if (!requestId) {
      return;
    }

    try {
      await chatCancel({ requestId });
    } catch (error) {
      console.error("Failed to cancel inference", error);
    }
  }, []);

  const clearConversationHistory = useCallback(async () => {
    if (isStreaming || voiceCapture) {
      return;
    }

    try {
      await conversationClear();
      setMessages([]);
      setLoadError(null);
    } catch (error) {
      const message =
        error instanceof Error
          ? error.message
          : "Failed to clear conversation history.";
      setLoadError(message);
      console.error("Failed to clear conversation", error);
    }
  }, [isStreaming, voiceCapture]);

  const trackExternalRequest = useCallback(
    (requestId: string, label?: string) => {
      const trimmed = requestId.trim();
      if (!trimmed || isStreaming || isHydrating) {
        return;
      }

      const assistantId = createId();
      activeRequestIdRef.current = trimmed;
      activeAssistantIdRef.current = assistantId;
      streamingTextRef.current = "";
      voiceOriginatedRef.current = false;
      setIsStreaming(true);

      const userMessage: ChatMessage = {
        id: createId(),
        role: "user",
        content: label?.trim() || "Resume task",
        status: "complete",
      };
      const assistantMessage: ChatMessage = {
        id: assistantId,
        role: "assistant",
        content: "",
        status: "streaming",
      };
      setMessages((prev) => [...prev, userMessage, assistantMessage]);
    },
    [isStreaming, isHydrating],
  );

  const respondToApproval = useCallback(
    (messageId: string, state: Exclude<ApprovalState, "pending">) => {
      // Read approvalId from the ref *before* setState. Updaters may run after
      // this handler continues, so capturing inside setState dropped the backend notify.
      const target = messagesRef.current.find(
        (message) =>
          message.id === messageId &&
          message.approval !== undefined &&
          message.approval.state === "pending",
      );
      const approvalId = target?.approval?.approvalId;
      if (!approvalId) {
        return;
      }

      setMessages((prev) =>
        prev.map((message) => {
          if (
            message.id !== messageId ||
            !message.approval ||
            message.approval.state !== "pending"
          ) {
            return message;
          }

          return {
            ...message,
            approval: {
              ...message.approval,
              state,
            },
          };
        }),
      );

      void permissionsRespond({
        approvalId,
        allowed: state === "allowed",
      }).catch((error: unknown) => {
        console.error("Failed to respond to permission ask", error);
        setMessages((prev) =>
          prev.map((message) =>
            message.id === messageId &&
            message.approval?.approvalId === approvalId
              ? {
                  ...message,
                  approval: {
                    ...message.approval,
                    state: "pending",
                  },
                }
              : message,
          ),
        );
      });
    },
    [],
  );

  return {
    messages,
    isStreaming,
    isHydrating,
    loadError,
    speakReplies,
    setSpeakReplies,
    speechError,
    speechUiState,
    draft,
    setDraft,
    isListening,
    isProcessing,
    isSpeaking,
    listenAvailable,
    sendMessage,
    toggleListen,
    cancelListen,
    cancelSpeaking,
    cancelStreaming,
    clearConversationHistory,
    respondToApproval,
    trackExternalRequest,
  };
}
