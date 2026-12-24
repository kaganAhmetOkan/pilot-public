import { Text } from "@radix-ui/themes";

import type { SpeechUiState } from "../chat.speech";
import { speechStatusLabel } from "../chat.speech";

type SpeechStatusLineProps = {
  state: SpeechUiState;
};

export function SpeechStatusLine({ state }: SpeechStatusLineProps) {
  const label = speechStatusLabel(state);
  if (!label) {
    return null;
  }

  return (
    <Text
      size="2"
      color={state === "listening" ? "red" : "gray"}
      mx="4"
      mt="2"
      mb="1"
      role="status"
      aria-live="polite"
      className="speech-status-line"
    >
      {label}
    </Text>
  );
}
