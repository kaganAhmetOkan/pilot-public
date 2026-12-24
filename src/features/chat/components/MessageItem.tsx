import { CheckIcon, Cross2Icon } from "@radix-ui/react-icons";
import { Box, Button, Flex, ScrollArea, Text } from "@radix-ui/themes";

import type { ApprovalState, ChatMessage } from "../chat.types";
import { MarkdownContent } from "./MarkdownContent";
import { RunStatusLine } from "./RunStatusLine";
import { StreamingText } from "./StreamingText";
import { ToolActivityList } from "./ToolActivityList";

type MessageItemProps = {
  message: ChatMessage;
  onApproval: (
    messageId: string,
    state: Exclude<ApprovalState, "pending">,
  ) => void;
};

export function MessageItem({ message, onApproval }: MessageItemProps) {
  const isUser = message.role === "user";
  const isStreaming = message.status === "streaming";
  const isError =
    message.status === "error" || message.status === "cancelled";
  const useMarkdown =
    !isUser && message.status === "complete" && message.content.length > 0;
  const approval = message.approval;
  const showApprovalActions =
    !isUser &&
    !isError &&
    approval !== undefined &&
    approval.state === "pending";
  const showApprovalStatus =
    !isUser &&
    approval !== undefined &&
    (approval.state === "allowed" || approval.state === "denied");

  return (
    <Flex
      justify={isUser ? "end" : "start"}
      width="100%"
      px="4"
      py="2"
    >
      <Box
        maxWidth="min(720px, 92%)"
        p="3"
        style={{
          borderRadius: "var(--radius-4)",
          background: isUser
            ? "var(--accent-4)"
            : isError
              ? "var(--red-3)"
              : "var(--gray-3)",
        }}
      >
        <Text
          as="p"
          size="1"
          weight="medium"
          color={isUser ? "iris" : isError ? "red" : "gray"}
          mb="1"
          highContrast
        >
          {isUser ? "You" : "Pilot"}
        </Text>

        {isError && message.errorMessage && !message.content ? (
          <Text as="p" size="3" color="red" m="0" className="chat-message-content">
            {message.errorMessage}
          </Text>
        ) : (
          <>
            {useMarkdown ? (
              <MarkdownContent content={message.content} />
            ) : (
              <StreamingText
                content={message.content}
                isStreaming={isStreaming}
              />
            )}
            {isError && message.errorMessage ? (
              <Text as="p" size="2" color="red" mt="2" mb="0">
                {message.errorMessage}
              </Text>
            ) : null}
          </>
        )}

        {message.runStatus ? <RunStatusLine status={message.runStatus} /> : null}

        {message.toolActivity && message.toolActivity.length > 0 ? (
          <ToolActivityList activities={message.toolActivity} />
        ) : null}

        {showApprovalActions ? (
          <Flex direction="column" gap="2" mt="3">
            <ScrollArea
              type="auto"
              scrollbars="vertical"
              style={{ maxHeight: 220 }}
            >
              <Text
                as="p"
                size="2"
                color="gray"
                m="0"
                style={{
                  whiteSpace: "pre-wrap",
                  wordBreak: "break-word",
                  fontFamily: "ui-monospace, SFMono-Regular, Menlo, Consolas, monospace",
                }}
              >
                {approval.prompt}
              </Text>
            </ScrollArea>
            <Flex gap="2">
              <Button
                size="2"
                variant="solid"
                color="green"
                onClick={() => onApproval(message.id, "allowed")}
              >
                <CheckIcon />
                Allow
              </Button>
              <Button
                size="2"
                variant="soft"
                color="red"
                onClick={() => onApproval(message.id, "denied")}
              >
                <Cross2Icon />
                Deny
              </Button>
            </Flex>
          </Flex>
        ) : null}

        {showApprovalStatus ? (
          <Text
            as="p"
            size="2"
            mt="3"
            mb="0"
            color={approval.state === "allowed" ? "green" : "red"}
          >
            {approval.state === "allowed" ? "Allowed" : "Denied"}
          </Text>
        ) : null}
      </Box>
    </Flex>
  );
}
