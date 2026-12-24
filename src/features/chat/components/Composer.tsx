import { Cross2Icon, PaperPlaneIcon, StopIcon } from "@radix-ui/react-icons";
import { Button, Flex, IconButton, TextArea } from "@radix-ui/themes";
import { type SubmitEvent, type KeyboardEvent, useId } from "react";

import { MicrophoneIcon } from "./MicrophoneIcon";

type ComposerProps = {
  disabled: boolean;
  isStreaming: boolean;
  isListening: boolean;
  isProcessing: boolean;
  isSpeaking: boolean;
  listenAvailable: boolean;
  draft: string;
  onDraftChange: (value: string) => void;
  onSend: (text: string) => void;
  onCancel: () => void;
  onCancelSpeaking: () => void;
  onToggleListen: () => void;
  onCancelListen: () => void;
};

export function Composer({
  disabled,
  isStreaming,
  isListening,
  isProcessing,
  isSpeaking,
  listenAvailable,
  draft,
  onDraftChange,
  onSend,
  onCancel,
  onCancelSpeaking,
  onToggleListen,
  onCancelListen,
}: ComposerProps) {
  const inputId = useId();
  const voiceCapture = isListening || isProcessing;
  const canSendTyped = !disabled && !voiceCapture && draft.trim().length > 0;
  const canCommitListen = isListening && !disabled;
  const canSend = canSendTyped || canCommitListen;
  const showStop = isStreaming || isSpeaking;

  function handleSubmit(event?: SubmitEvent) {
    event?.preventDefault();
    if (canCommitListen) {
      onToggleListen();
      return;
    }
    if (!canSendTyped) {
      return;
    }

    onSend(draft);
    onDraftChange("");
  }

  function handleKeyDown(event: KeyboardEvent<HTMLTextAreaElement>) {
    if (voiceCapture && event.key === "Escape") {
      event.preventDefault();
      onCancelListen();
      return;
    }
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      handleSubmit();
    }
  }

  function handleStop() {
    if (isStreaming) {
      onCancel();
      return;
    }
    if (isSpeaking) {
      onCancelSpeaking();
    }
  }

  const formClassName = [
    "composer-form",
    isListening ? "composer-form--listening" : "",
    isProcessing ? "composer-form--processing" : "",
    isSpeaking && !isStreaming ? "composer-form--speaking" : "",
  ]
    .filter(Boolean)
    .join(" ");

  return (
    <form className={formClassName} onSubmit={handleSubmit}>
      <Flex gap="3" align="end" p="3">
        <TextArea
          id={inputId}
          name="message"
          size="3"
          resize="none"
          placeholder={
            isListening
              ? "Listening… speak your goal"
              : isProcessing
                ? "Processing…"
                : "Message Pilot…"
          }
          value={draft}
          disabled={disabled || voiceCapture}
          onChange={(event) => onDraftChange(event.target.value)}
          onKeyDown={handleKeyDown}
          style={{ flex: 1, minHeight: "3rem", maxHeight: "10rem" }}
          aria-label="Message"
        />
        {showStop ? (
          <Button
            type="button"
            size="3"
            color="red"
            variant="soft"
            onClick={handleStop}
            highContrast
            className="composer-action-btn"
          >
            <StopIcon />
            Stop
          </Button>
        ) : (
          <Flex gap="2" align="end">
            <IconButton
              type="button"
              size="3"
              variant="soft"
              color={isListening ? "red" : undefined}
              disabled={
                isListening
                  ? disabled
                  : disabled || isProcessing || !listenAvailable
              }
              onClick={isListening ? onCancelListen : onToggleListen}
              title={
                isListening
                  ? "Cancel listening without sending"
                  : !listenAvailable
                    ? "Voice input unavailable — type instead"
                    : isProcessing
                      ? "Still processing"
                      : "Start voice input"
              }
              aria-label={
                isListening
                  ? "Cancel listening"
                  : "Start voice input"
              }
              aria-pressed={isListening}
              className="composer-mic-btn"
            >
              {isListening ? <Cross2Icon /> : <MicrophoneIcon />}
            </IconButton>
            <Button
              type="submit"
              size="3"
              disabled={!canSend}
              highContrast
              title={
                canCommitListen ? "Stop listening and send" : undefined
              }
              aria-label={canCommitListen ? "Stop listening and send" : "Send"}
              className="composer-action-btn"
            >
              <PaperPlaneIcon />
              Send
            </Button>
          </Flex>
        )}
      </Flex>
    </form>
  );
}
