import { Text } from "@radix-ui/themes";

type RunStatusLineProps = {
  status: string;
};

/** Thin app-owned run summary above the tool activity list. */
export function RunStatusLine({ status }: RunStatusLineProps) {
  return (
    <Text as="p" size="1" color="gray" mt="3" mb="0">
      {status}
    </Text>
  );
}
