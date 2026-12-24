import { Flex, Text } from "@radix-ui/themes";
import { useEffect, useRef } from "react";

import type { ApprovalState, ChatMessage } from "../chat.types";
import { MessageItem } from "./MessageItem";

type MessageListProps = {
  messages: ChatMessage[];
  onApproval: (
    messageId: string,
    state: Exclude<ApprovalState, "pending">,
  ) => void;
};

export function MessageList({ messages, onApproval }: MessageListProps) {
  const scrollRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const container = scrollRef.current;
    if (!container) {
      return;
    }

    container.scrollTop = container.scrollHeight;
  }, [messages]);

  if (messages.length === 0) {
    return (
      <div ref={scrollRef} className="chat-scroll">
        <Flex
          height="100%"
          align="center"
          justify="center"
          direction="column"
          gap="2"
          px="4"
        >
          <Text size="5" weight="medium">
            Pilot
          </Text>
          <Text size="3" color="gray" align="center">
            Send a message to chat with your local model. Make sure Ollama is
            running with the configured model.
          </Text>
        </Flex>
      </div>
    );
  }

  return (
    <div ref={scrollRef} className="chat-scroll">
      <Flex direction="column" py="3" gap="1">
        {messages.map((message) => (
          <MessageItem
            key={message.id}
            message={message}
            onApproval={onApproval}
          />
        ))}
      </Flex>
    </div>
  );
}
