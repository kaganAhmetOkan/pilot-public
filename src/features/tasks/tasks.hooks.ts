import { useCallback, useMemo, useState } from "react";

import type { StoredTask, TaskKind, TaskStatus } from "../../shared/contracts";
import {
  tasksCancel,
  tasksClearFinished,
  tasksDelete,
  tasksDeleteAll,
  tasksGet,
  tasksList,
  tasksPause,
  tasksRespond,
  tasksResume,
} from "./tasks.services";

export type StatusFilter = "all" | "active" | "finished";
export type KindFilter = "all" | TaskKind;

const ACTIVE_STATUSES: ReadonlySet<TaskStatus> = new Set([
  "pending",
  "running",
  "waitingAuth",
  "paused",
]);

const FINISHED_STATUSES: ReadonlySet<TaskStatus> = new Set([
  "completed",
  "partial",
  "failed",
  "cancelled",
  "interrupted",
]);

function isCancellable(status: StoredTask["status"]): boolean {
  return ACTIVE_STATUSES.has(status);
}

function matchesStatusFilter(
  status: TaskStatus,
  filter: StatusFilter,
): boolean {
  if (filter === "all") {
    return true;
  }
  if (filter === "active") {
    return ACTIVE_STATUSES.has(status);
  }
  return FINISHED_STATUSES.has(status);
}

function matchesKindFilter(kind: TaskKind, filter: KindFilter): boolean {
  return filter === "all" || kind === filter;
}

function matchesSearch(goal: string, query: string): boolean {
  const trimmed = query.trim().toLowerCase();
  if (!trimmed) {
    return true;
  }
  return goal.toLowerCase().includes(trimmed);
}

export function useTasks() {
  const [tasks, setTasks] = useState<StoredTask[]>([]);
  const [selected, setSelected] = useState<StoredTask | null>(null);
  const [isLoading, setIsLoading] = useState(false);
  const [isBusy, setIsBusy] = useState(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);
  const [statusFilter, setStatusFilter] = useState<StatusFilter>("all");
  const [kindFilter, setKindFilter] = useState<KindFilter>("all");
  const [searchQuery, setSearchQuery] = useState("");

  const filteredTasks = useMemo(
    () =>
      tasks.filter(
        (task) =>
          matchesStatusFilter(task.status, statusFilter) &&
          matchesKindFilter(task.kind, kindFilter) &&
          matchesSearch(task.goal, searchQuery),
      ),
    [tasks, statusFilter, kindFilter, searchQuery],
  );

  const refresh = useCallback(async () => {
    setErrorMessage(null);
    setIsLoading(true);
    try {
      const next = await tasksList();
      setTasks(next);
      setSelected((current) => {
        if (!current) {
          return null;
        }
        return next.find((task) => task.id === current.id) ?? null;
      });
    } catch (error) {
      setErrorMessage(
        error instanceof Error ? error.message : "Failed to load tasks",
      );
    } finally {
      setIsLoading(false);
    }
  }, []);

  const selectTask = useCallback(async (id: string) => {
    setErrorMessage(null);
    setIsBusy(true);
    try {
      const detail = await tasksGet({ id });
      setSelected(detail);
      return detail;
    } catch (error) {
      setErrorMessage(
        error instanceof Error ? error.message : "Failed to load task",
      );
      return null;
    } finally {
      setIsBusy(false);
    }
  }, []);

  const runAction = useCallback(
    async (action: () => Promise<StoredTask>): Promise<StoredTask | null> => {
      setErrorMessage(null);
      setIsBusy(true);
      try {
        const updated = await action();
        await refresh();
        const detail = await tasksGet({ id: updated.id });
        setSelected(detail);
        return detail;
      } catch (error) {
        setErrorMessage(
          error instanceof Error ? error.message : "Task action failed",
        );
        return null;
      } finally {
        setIsBusy(false);
      }
    },
    [refresh],
  );

  const cancelTask = useCallback(
    async (id: string) => runAction(() => tasksCancel({ id })),
    [runAction],
  );

  const pauseTask = useCallback(
    async (id: string) => runAction(() => tasksPause({ id })),
    [runAction],
  );

  const resumeTask = useCallback(
    async (
      id: string,
      options?: { onStarted?: (task: StoredTask) => void },
    ) => {
      setErrorMessage(null);
      setIsBusy(true);
      try {
        const started = await tasksResume({ id });
        options?.onStarted?.(started);
        await refresh();
        const detail = await tasksGet({ id: started.id });
        setSelected(detail);
        return started;
      } catch (error) {
        setErrorMessage(
          error instanceof Error ? error.message : "Task action failed",
        );
        return null;
      } finally {
        setIsBusy(false);
      }
    },
    [refresh],
  );

  const respondTask = useCallback(
    async (id: string, allowed: boolean) =>
      runAction(() => tasksRespond({ id, allowed })),
    [runAction],
  );

  const deleteTask = useCallback(
    async (id: string) => {
      setErrorMessage(null);
      setIsBusy(true);
      try {
        await tasksDelete({ id });
        setSelected((current) => (current?.id === id ? null : current));
        await refresh();
        return true;
      } catch (error) {
        setErrorMessage(
          error instanceof Error ? error.message : "Failed to delete task",
        );
        return false;
      } finally {
        setIsBusy(false);
      }
    },
    [refresh],
  );

  const clearFinished = useCallback(async () => {
    setErrorMessage(null);
    setIsBusy(true);
    try {
      await tasksClearFinished();
      setSelected((current) => {
        if (!current || !FINISHED_STATUSES.has(current.status)) {
          return current;
        }
        return null;
      });
      await refresh();
      return true;
    } catch (error) {
      setErrorMessage(
        error instanceof Error
          ? error.message
          : "Failed to clear finished tasks",
      );
      return false;
    } finally {
      setIsBusy(false);
    }
  }, [refresh]);

  const deleteAll = useCallback(async () => {
    setErrorMessage(null);
    setIsBusy(true);
    try {
      await tasksDeleteAll();
      setSelected(null);
      await refresh();
      return true;
    } catch (error) {
      setErrorMessage(
        error instanceof Error ? error.message : "Failed to delete all tasks",
      );
      return false;
    } finally {
      setIsBusy(false);
    }
  }, [refresh]);

  const clearSelected = useCallback(() => {
    setSelected(null);
  }, []);

  return {
    tasks,
    filteredTasks,
    selected,
    isLoading,
    isBusy,
    errorMessage,
    statusFilter,
    setStatusFilter,
    kindFilter,
    setKindFilter,
    searchQuery,
    setSearchQuery,
    refresh,
    selectTask,
    cancelTask,
    pauseTask,
    resumeTask,
    respondTask,
    deleteTask,
    clearFinished,
    deleteAll,
    isCancellable,
    clearSelected,
  };
}
