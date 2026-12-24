import { Text } from "@radix-ui/themes";

type StreamingTextProps = {
  content: string;
  isStreaming: boolean;
};

export function StreamingText({ content, isStreaming }: StreamingTextProps) {
  return (
    <Text as="p" size="3" className="chat-message-content" m="0">
      {content}
      {isStreaming ? <span className="stream-caret" aria-hidden="true">▍</span> : null}
    </Text>
  );
}
