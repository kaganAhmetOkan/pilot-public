import { TrashIcon } from "@radix-ui/react-icons";
import {
  Badge,
  Button,
  Dialog,
  Flex,
  IconButton,
  ScrollArea,
  Text,
} from "@radix-ui/themes";
import { useEffect } from "react";

import type { FsOperation } from "../../../shared/contracts";
import { useDirectoryPermissions } from "../permissions.hooks";

type DirectoryAccessDialogProps = {
  open: boolean;
  onOpenChange: (open: boolean) => void;
};

function operationLabel(operation: FsOperation): string {
  switch (operation) {
    case "write":
      return "Write";
    case "delete":
      return "Delete";
    case "read":
      return "Read";
  }
}

function operationBadgeColor(
  operation: FsOperation,
): "blue" | "orange" | "red" {
  switch (operation) {
    case "write":
      return "orange";
    case "delete":
      return "red";
    case "read":
      return "blue";
  }
}

export function DirectoryAccessDialog({
  open,
  onOpenChange,
}: DirectoryAccessDialogProps) {
  const {
    grants,
    isLoading,
    isBusy,
    errorMessage,
    addDirectory,
    removeGrant,
    refresh,
  } = useDirectoryPermissions();

  useEffect(() => {
    if (open) {
      void refresh();
    }
  }, [open, refresh]);

  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Content maxWidth="32rem">
        <Dialog.Title>Directory access</Dialog.Title>
        <Dialog.Description size="2" mb="3">
          Grant read, write, and/or delete access to specific folders for this
          session. Operations are separate: read does not allow creating or
          editing files; write does not allow deleting; delete does not allow
          reading or writing.
        </Dialog.Description>

        <Flex direction="column" gap="3">
          <Flex justify="between" align="center" gap="3" wrap="wrap">
            <Text size="2" color="gray">
              {isLoading
                ? "Loading…"
                : grants.length === 0
                  ? "No directories authorized"
                  : `${grants.length} grant${grants.length === 1 ? "" : "s"}`}
            </Text>
            <Flex gap="2" wrap="wrap">
              <Button
                size="2"
                variant="soft"
                onClick={() => {
                  void addDirectory("read");
                }}
                disabled={isBusy}
              >
                Add read
              </Button>
              <Button
                size="2"
                onClick={() => {
                  void addDirectory("write");
                }}
                disabled={isBusy}
              >
                Add write
              </Button>
              <Button
                size="2"
                color="red"
                variant="soft"
                onClick={() => {
                  void addDirectory("delete");
                }}
                disabled={isBusy}
              >
                Add delete
              </Button>
            </Flex>
          </Flex>

          {errorMessage !== null && (
            <Text size="2" color="red">
              {errorMessage}
            </Text>
          )}

          <ScrollArea type="auto" scrollbars="vertical" style={{ maxHeight: 240 }}>
            <Flex direction="column" gap="2" pr="2">
              {grants.map((grant) => (
                <Flex
                  key={grant.id}
                  align="center"
                  justify="between"
                  gap="3"
                  p="2"
                  style={{
                    border: "1px solid var(--gray-6)",
                    borderRadius: "var(--radius-2)",
                    background: "var(--gray-2)",
                  }}
                >
                  <Flex direction="column" gap="1" style={{ minWidth: 0, flex: 1 }}>
                    <Badge
                      size="1"
                      color={operationBadgeColor(grant.operation)}
                      variant="soft"
                      style={{ width: "fit-content" }}
                    >
                      {operationLabel(grant.operation)}
                    </Badge>
                    <Text size="2" style={{ wordBreak: "break-all" }}>
                      {grant.path}
                    </Text>
                  </Flex>
                  <IconButton
                    size="1"
                    variant="soft"
                    color="red"
                    highContrast
                    aria-label={`Revoke ${operationLabel(grant.operation).toLowerCase()} access to ${grant.path}`}
                    disabled={isBusy}
                    onClick={() => {
                      void removeGrant(grant.id);
                    }}
                  >
                    <TrashIcon />
                  </IconButton>
                </Flex>
              ))}
            </Flex>
          </ScrollArea>
        </Flex>

        <Flex gap="3" mt="4" justify="end">
          <Dialog.Close>
            <Button variant="soft" color="gray">
              Close
            </Button>
          </Dialog.Close>
        </Flex>
      </Dialog.Content>
    </Dialog.Root>
  );
}
