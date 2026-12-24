import { useCallback, useState } from "react";

import type { MemoryRecord } from "../../shared/contracts";
import {
  memoryCreate,
  memoryDelete,
  memoryList,
  memorySearch,
  memoryUpdate,
} from "./memory.services";

export function useMemories() {
  const [memories, setMemories] = useState<MemoryRecord[]>([]);
  const [isLoading, setIsLoading] = useState(false);
  const [isBusy, setIsBusy] = useState(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [searchQuery, setSearchQuery] = useState("");

  const refresh = useCallback(async (query = "") => {
    setErrorMessage(null);
    setIsLoading(true);
    try {
      const trimmed = query.trim();
      const next =
        trimmed.length === 0
          ? await memoryList()
          : await memorySearch({ query: trimmed });
      setMemories(next);
    } catch (error) {
      setErrorMessage(
        error instanceof Error ? error.message : "Failed to load memories",
      );
    } finally {
      setIsLoading(false);
    }
  }, []);

  const createMemory = useCallback(
    async (title: string, body: string) => {
      setErrorMessage(null);
      setIsBusy(true);
      try {
        await memoryCreate({ title, body });
        await refresh(searchQuery);
        return true;
      } catch (error) {
        setErrorMessage(
          error instanceof Error ? error.message : "Failed to create memory",
        );
        return false;
      } finally {
        setIsBusy(false);
      }
    },
    [refresh, searchQuery],
  );

  const updateMemory = useCallback(
    async (id: string, title: string, body: string) => {
      setErrorMessage(null);
      setIsBusy(true);
      try {
        await memoryUpdate({ id, title, body });
        await refresh(searchQuery);
        return true;
      } catch (error) {
        setErrorMessage(
          error instanceof Error ? error.message : "Failed to update memory",
        );
        return false;
      } finally {
        setIsBusy(false);
      }
    },
    [refresh, searchQuery],
  );

  const removeMemory = useCallback(
    async (id: string) => {
      setErrorMessage(null);
      setIsBusy(true);
      try {
        await memoryDelete({ id });
        await refresh(searchQuery);
        return true;
      } catch (error) {
        setErrorMessage(
          error instanceof Error ? error.message : "Failed to delete memory",
        );
        return false;
      } finally {
        setIsBusy(false);
      }
    },
    [refresh, searchQuery],
  );

  return {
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
  };
}
