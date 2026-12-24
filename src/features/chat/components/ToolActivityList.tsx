import { CheckIcon, Cross2Icon } from "@radix-ui/react-icons";
import { Flex, Text } from "@radix-ui/themes";

import type { ToolActivity } from "../chat.types";

type ToolActivityListProps = {
  activities: ToolActivity[];
};

export function ToolActivityList({ activities }: ToolActivityListProps) {
  if (activities.length === 0) {
    return null;
  }

  return (
    <Flex direction="column" gap="2" mt="3">
      <Text as="p" size="1" weight="medium" color="gray" m="0">
        Tools
      </Text>
      {activities.map((activity) => (
        <Flex
          key={activity.id}
          direction="column"
          gap="1"
          p="2"
          style={{
            borderRadius: "var(--radius-2)",
            border: "1px solid var(--gray-6)",
            background: "var(--gray-2)",
          }}
        >
          <Flex align="center" gap="2">
            {activity.success ? (
              <CheckIcon color="var(--green-11)" />
            ) : (
              <Cross2Icon color="var(--red-11)" />
            )}
            <Text
              as="span"
              size="2"
              weight="medium"
              color={activity.success ? "green" : "red"}
            >
              {activity.toolId}
            </Text>
          </Flex>
          {activity.path ? (
            <Text
              as="p"
              size="1"
              color="gray"
              m="0"
              style={{ wordBreak: "break-all" }}
            >
              {activity.path}
            </Text>
          ) : null}
          <Text
            as="p"
            size="1"
            color="gray"
            m="0"
            style={{ whiteSpace: "pre-wrap", wordBreak: "break-word" }}
          >
            {activity.summary}
          </Text>
        </Flex>
      ))}
    </Flex>
  );
}
