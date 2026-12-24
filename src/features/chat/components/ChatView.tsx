import {
  HamburgerMenuIcon,
  SpeakerLoudIcon,
  SpeakerOffIcon,
  TrashIcon,
} from "@radix-ui/react-icons";
import { DropdownMenu, Flex, Heading, IconButton, Text } from "@radix-ui/themes";
import { useEffect, useState } from "react";

import { MemoriesDialog } from "../../memory";
import { DirectoryAccessDialog } from "../../permissions";
import { TasksDialog } from "../../tasks";
import { useConversation } from "../chat.hooks";
import { chatGetModel } from "../chat.services";
import { Composer } from "./Composer";
import { MessageList } from "./MessageList";
import { SpeechStatusLine } from "./SpeechStatusLine";

export function ChatView() {
  const {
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
  } = useConversation();
  const [permissionsOpen, setPermissionsOpen] = useState(false);
  const [memoriesOpen, setMemoriesOpen] = useState(false);
  const [tasksOpen, setTasksOpen] = useState(false);
  const [model, setModel] = useState<string | null>(null);
  const voiceCapture = isListening || isProcessing;

  useEffect(() => {
    let cancelled = false;
    void chatGetModel()
      .then((value) => {
        if (!cancelled && value.trim().length > 0) {
          setModel(value.trim());
        }
      })
      .catch(() => {
        // Frontend-only Vite has no Tauri backend; omit the label.
      });
    return () => {
      cancelled = true;
    };
  }, []);

  return (
    <div className="chat-column">
      <header className="chat-header">
        <Flex direction="column" gap="0" minWidth="0">
          <Heading size="4" weight="medium">
            Pilot
          </Heading>
          {model ? (
            <Text size="1" color="gray" truncate title={model}>
              {model}
            </Text>
          ) : null}
        </Flex>
        <Flex gap="2" align="center" wrap="wrap">
          <IconButton
            size="2"
            variant={speakReplies ? "solid" : "soft"}
            highContrast={speakReplies}
            disabled={voiceCapture}
            onClick={() => {
              setSpeakReplies(!speakReplies);
            }}
            title={
              speakReplies
                ? "Spoken replies on"
                : "Speak replies (typed turns)"
            }
            aria-label={
              speakReplies
                ? "Spoken replies on"
                : "Speak replies (typed turns)"
            }
            aria-pressed={speakReplies}
          >
            {speakReplies ? <SpeakerLoudIcon /> : <SpeakerOffIcon />}
          </IconButton>
          <IconButton
            size="2"
            variant="ghost"
            disabled={
              isStreaming ||
              isHydrating ||
              voiceCapture ||
              messages.length === 0
            }
            onClick={() => {
              void clearConversationHistory();
            }}
            title="Clear chat history"
            aria-label="Clear chat history"
          >
            <TrashIcon />
          </IconButton>
          <DropdownMenu.Root>
            <DropdownMenu.Trigger>
              <IconButton
                size="2"
                variant="soft"
                disabled={voiceCapture}
                title="Open menu"
                aria-label="Open menu"
              >
                <HamburgerMenuIcon />
              </IconButton>
            </DropdownMenu.Trigger>
            <DropdownMenu.Content align="end">
              <DropdownMenu.Item
                onSelect={() => {
                  setTasksOpen(true);
                }}
              >
                Tasks
              </DropdownMenu.Item>
              <DropdownMenu.Item
                onSelect={() => {
                  setMemoriesOpen(true);
                }}
              >
                Memories
              </DropdownMenu.Item>
              <DropdownMenu.Item
                onSelect={() => {
                  setPermissionsOpen(true);
                }}
              >
                Directories
              </DropdownMenu.Item>
            </DropdownMenu.Content>
          </DropdownMenu.Root>
        </Flex>
      </header>

      {loadError ? (
        <Text size="2" color="red" mx="4" mt="2">
          {loadError}
        </Text>
      ) : null}
      {speechError ? (
        <Text size="2" color="red" mx="4" mt="2" role="alert">
          {speechError}
        </Text>
      ) : null}

      <MessageList messages={messages} onApproval={respondToApproval} />
      <SpeechStatusLine state={speechUiState} />
      <Composer
        disabled={isStreaming || isHydrating}
        isStreaming={isStreaming}
        isListening={isListening}
        isProcessing={isProcessing}
        isSpeaking={isSpeaking}
        listenAvailable={listenAvailable}
        draft={draft}
        onDraftChange={setDraft}
        onSend={(text) => {
          void sendMessage(text);
        }}
        onCancel={() => {
          void cancelStreaming();
        }}
        onCancelSpeaking={() => {
          void cancelSpeaking();
        }}
        onToggleListen={() => {
          void toggleListen();
        }}
        onCancelListen={() => {
          void cancelListen();
        }}
      />

      <DirectoryAccessDialog
        open={permissionsOpen}
        onOpenChange={setPermissionsOpen}
      />
      <MemoriesDialog open={memoriesOpen} onOpenChange={setMemoriesOpen} />
      <TasksDialog
        open={tasksOpen}
        onOpenChange={setTasksOpen}
        onResumeStarted={(requestId, goal) => {
          trackExternalRequest(requestId, `Resume: ${goal}`);
        }}
      />
    </div>
  );
}
