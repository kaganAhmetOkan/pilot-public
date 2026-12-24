import { Pencil1Icon, TrashIcon } from "@radix-ui/react-icons";
import {
  Button,
  Dialog,
  Flex,
  IconButton,
  ScrollArea,
  Text,
  TextArea,
  TextField,
} from "@radix-ui/themes";
import { useEffect, useState } from "react";

import type { MemoryRecord } from "../../../shared/contracts";
import { useMemories } from "../memory.hooks";

type MemoriesDialogProps = {
  open: boolean;
  onOpenChange: (open: boolean) => void;
};

type EditorState =
  | { mode: "create" }
  | { mode: "edit"; memory: MemoryRecord }
  | null;

export function MemoriesDialog({ open, onOpenChange }: MemoriesDialogProps) {
  const {
    memories,
    isLoading,
    isBusy,
    errorMessage,
    searchQuery,
    setSearchQuery,
    refresh,
    createMemory,
    updateMemory,
    removeMemory,
  } = useMemories();
  const [editor, setEditor] = useState<EditorState>(null);
  const [title, setTitle] = useState("");
  const [body, setBody] = useState("");

  useEffect(() => {
    if (!open) {
      return;
    }
    setSearchQuery("");
    setEditor(null);
    setTitle("");
    setBody("");
    void refresh("");
  }, [open, refresh, setSearchQuery]);

  const openCreate = () => {
    setEditor({ mode: "create" });
    setTitle("");
    setBody("");
  };

  const openEdit = (memory: MemoryRecord) => {
    setEditor({ mode: "edit", memory });
    setTitle(memory.title);
    setBody(memory.body);
  };

  const closeEditor = () => {
    setEditor(null);
    setTitle("");
    setBody("");
  };

  const saveEditor = async () => {
    if (!editor) {
      return;
    }
    const ok =
      editor.mode === "create"
        ? await createMemory(title, body)
        : await updateMemory(editor.memory.id, title, body);
    if (ok) {
      closeEditor();
    }
  };

  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Content maxWidth="36rem">
        <Dialog.Title>Memories</Dialog.Title>
        <Dialog.Description size="2" mb="3">
          Explicit notes Pilot can use later. Memories do not grant
          directory permissions. Clearing chat does not delete memories.
        </Dialog.Description>

        <Flex direction="column" gap="3">
          <Flex gap="2" align="center" wrap="wrap">
            <TextField.Root
              size="2"
              placeholder="Search memories…"
              value={searchQuery}
              onChange={(event) => {
                setSearchQuery(event.target.value);
              }}
              onKeyDown={(event) => {
                if (event.key === "Enter") {
                  void refresh(searchQuery);
                }
              }}
              style={{ flex: 1, minWidth: "12rem" }}
              disabled={isBusy}
            />
            <Button
              size="2"
              variant="soft"
              disabled={isBusy}
              onClick={() => {
                void refresh(searchQuery);
              }}
            >
              Search
            </Button>
            <Button size="2" disabled={isBusy} onClick={openCreate}>
              Add
            </Button>
          </Flex>

          {errorMessage !== null && (
            <Text size="2" color="red">
              {errorMessage}
            </Text>
          )}

          {editor !== null && (
            <Flex
              direction="column"
              gap="2"
              p="3"
              style={{
                border: "1px solid var(--gray-6)",
                borderRadius: "var(--radius-2)",
                background: "var(--gray-2)",
              }}
            >
              <Text size="2" weight="medium">
                {editor.mode === "create" ? "New memory" : "Edit memory"}
              </Text>
              <TextField.Root
                size="2"
                placeholder="Title"
                value={title}
                onChange={(event) => {
                  setTitle(event.target.value);
                }}
                disabled={isBusy}
              />
              <TextArea
                size="2"
                placeholder="Details to remember"
                value={body}
                onChange={(event) => {
                  setBody(event.target.value);
                }}
                disabled={isBusy}
                rows={4}
              />
              <Flex gap="2" justify="end">
                <Button
                  size="2"
                  variant="soft"
                  color="gray"
                  disabled={isBusy}
                  onClick={closeEditor}
                >
                  Cancel
                </Button>
                <Button
                  size="2"
                  disabled={isBusy || title.trim().length === 0 || body.trim().length === 0}
                  onClick={() => {
                    void saveEditor();
                  }}
                >
                  Save
                </Button>
              </Flex>
            </Flex>
          )}

          <Text size="2" color="gray">
            {isLoading
              ? "Loading…"
              : memories.length === 0
                ? "No memories yet"
                : `${memories.length} memor${memories.length === 1 ? "y" : "ies"}`}
          </Text>

          <ScrollArea type="auto" scrollbars="vertical" style={{ maxHeight: 280 }}>
            <Flex direction="column" gap="2" pr="2">
              {memories.map((memory) => (
                <Flex
                  key={memory.id}
                  align="start"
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
                    <Text size="2" weight="medium">
                      {memory.title}
                    </Text>
                    <Text size="2" color="gray" style={{ whiteSpace: "pre-wrap" }}>
                      {memory.body}
                    </Text>
                  </Flex>
                  <Flex gap="1">
                    <IconButton
                      size="1"
                      variant="soft"
                      aria-label={`Edit memory ${memory.title}`}
                      disabled={isBusy}
                      onClick={() => {
                        openEdit(memory);
                      }}
                    >
                      <Pencil1Icon />
                    </IconButton>
                    <IconButton
                      size="1"
                      variant="soft"
                      color="red"
                      highContrast
                      aria-label={`Delete memory ${memory.title}`}
                      disabled={isBusy}
                      onClick={() => {
                        void removeMemory(memory.id);
                      }}
                    >
                      <TrashIcon />
                    </IconButton>
                  </Flex>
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
