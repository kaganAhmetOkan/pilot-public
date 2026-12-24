import {
  Badge,
  Button,
  Dialog,
  Flex,
  ScrollArea,
  Text,
  TextField,
} from "@radix-ui/themes";
import { useEffect } from "react";

import type { StoredTask, TaskStatus } from "../../../shared/contracts";
import {
  type KindFilter,
  type StatusFilter,
  useTasks,
} from "../tasks.hooks";

type TasksDialogProps = {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  /** When Resume starts a live orchestrator loop, chat can adopt its requestId. */
  onResumeStarted?: (requestId: string, goal: string) => void;
};

function statusLabel(status: TaskStatus): string {
  switch (status) {
    case "waitingAuth":
      return "Waiting for approval";
    case "partial":
      return "Partial";
    case "interrupted":
      return "Interrupted";
    default:
      return status.charAt(0).toUpperCase() + status.slice(1);
  }
}

function statusColor(
  status: TaskStatus,
): "gray" | "blue" | "orange" | "green" | "red" | "amber" {
  switch (status) {
    case "running":
    case "pending":
      return "blue";
    case "waitingAuth":
    case "paused":
      return "orange";
    case "completed":
      return "green";
    case "partial":
      return "amber";
    case "failed":
    case "cancelled":
    case "interrupted":
      return "red";
    default:
      return "gray";
  }
}

function formatTime(epochSecs: number | bigint): string {
  try {
    const secs = typeof epochSecs === "bigint" ? Number(epochSecs) : epochSecs;
    return new Date(secs * 1000).toLocaleString();
  } catch {
    return String(epochSecs);
  }
}

function FilterButton({
  label,
  active,
  disabled,
  onClick,
}: {
  label: string;
  active: boolean;
  disabled: boolean;
  onClick: () => void;
}) {
  return (
    <Button
      size="1"
      variant={active ? "solid" : "soft"}
      disabled={disabled}
      onClick={onClick}
    >
      {label}
    </Button>
  );
}

function TaskRow({
  task,
  active,
  disabled,
  onSelect,
}: {
  task: StoredTask;
  active: boolean;
  disabled: boolean;
  onSelect: () => void;
}) {
  return (
    <button
      type="button"
      className="tasks-row"
      disabled={disabled}
      onClick={onSelect}
      style={{
        display: "block",
        width: "100%",
        textAlign: "left",
        padding: "0.6rem 0.75rem",
        border: "1px solid var(--gray-a5)",
        borderRadius: "var(--radius-3)",
        background: active ? "var(--accent-a3)" : "transparent",
        cursor: disabled ? "default" : "pointer",
      }}
    >
      <Flex justify="between" align="start" gap="2">
        <Text size="2" weight="medium" style={{ minWidth: 0 }}>
          {task.goal}
        </Text>
        <Badge size="1" color={statusColor(task.status)}>
          {statusLabel(task.status)}
        </Badge>
      </Flex>
      <Text size="1" color="gray">
        {task.kind === "scheduled" ? "Scheduled" : "Chat"} ·{" "}
        {formatTime(task.updatedAt)} · {task.toolsSucceeded} ok ·{" "}
        {task.toolsFailed} failed
      </Text>
    </button>
  );
}

export function TasksDialog({
  open,
  onOpenChange,
  onResumeStarted,
}: TasksDialogProps) {
  const {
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
  } = useTasks();

  useEffect(() => {
    if (!open) {
      return;
    }
    clearSelected();
    setStatusFilter("all");
    setKindFilter("all");
    setSearchQuery("");
    void refresh();
  }, [
    open,
    refresh,
    clearSelected,
    setStatusFilter,
    setKindFilter,
    setSearchQuery,
  ]);

  const hasFilters =
    statusFilter !== "all" || kindFilter !== "all" || searchQuery.trim() !== "";

  const setStatus = (next: StatusFilter) => {
    setStatusFilter(next);
  };

  const setKind = (next: KindFilter) => {
    setKindFilter(next);
  };

  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Content maxWidth="40rem">
        <Dialog.Title>Tasks</Dialog.Title>
        <Dialog.Description size="2" mb="3">
          Durable task progress across restarts. Waiting approvals never
          auto-allow. Pause stops between model turns; Resume continues from
          recorded steps.
        </Dialog.Description>

        <Flex direction="column" gap="3">
          <Flex gap="2" align="center" wrap="wrap">
            <Button
              size="2"
              variant="soft"
              disabled={isLoading || isBusy}
              onClick={() => {
                void refresh();
              }}
            >
              Refresh
            </Button>
            {selected?.status === "running" ? (
              <Button
                size="2"
                variant="soft"
                disabled={isBusy}
                onClick={() => {
                  void pauseTask(selected.id);
                }}
              >
                Pause
              </Button>
            ) : null}
            {selected?.status === "paused" ? (
              <Button
                size="2"
                variant="soft"
                disabled={isBusy}
                onClick={() => {
                  const goal = selected.goal;
                  void resumeTask(selected.id, {
                    onStarted: (task) => {
                      if (task.requestId) {
                        onResumeStarted?.(task.requestId, goal);
                      }
                    },
                  });
                }}
              >
                Resume
              </Button>
            ) : null}
            {selected && isCancellable(selected.status) ? (
              <Button
                size="2"
                color="red"
                variant="soft"
                disabled={isBusy}
                onClick={() => {
                  void cancelTask(selected.id);
                }}
              >
                Cancel
              </Button>
            ) : null}
            {selected ? (
              <Button
                size="2"
                color="red"
                variant="soft"
                disabled={isBusy}
                onClick={() => {
                  void deleteTask(selected.id);
                }}
              >
                Delete
              </Button>
            ) : null}
            <Button
              size="2"
              variant="soft"
              disabled={isBusy || tasks.length === 0}
              onClick={() => {
                void clearFinished();
              }}
            >
              Clear finished
            </Button>
            <Button
              size="2"
              color="red"
              variant="soft"
              disabled={isBusy || tasks.length === 0}
              onClick={() => {
                if (
                  !window.confirm(
                    "Delete all tasks? Active work will be cancelled first.",
                  )
                ) {
                  return;
                }
                void deleteAll();
              }}
            >
              Delete all
            </Button>
          </Flex>

          <TextField.Root
            size="2"
            placeholder="Search goals…"
            value={searchQuery}
            disabled={isBusy}
            onChange={(event) => {
              setSearchQuery(event.target.value);
            }}
          />

          <Flex gap="2" align="center" wrap="wrap">
            <Text size="1" color="gray">
              Status
            </Text>
            <FilterButton
              label="All"
              active={statusFilter === "all"}
              disabled={isBusy}
              onClick={() => {
                setStatus("all");
              }}
            />
            <FilterButton
              label="Active"
              active={statusFilter === "active"}
              disabled={isBusy}
              onClick={() => {
                setStatus("active");
              }}
            />
            <FilterButton
              label="Finished"
              active={statusFilter === "finished"}
              disabled={isBusy}
              onClick={() => {
                setStatus("finished");
              }}
            />
            <Text size="1" color="gray">
              Kind
            </Text>
            <FilterButton
              label="All"
              active={kindFilter === "all"}
              disabled={isBusy}
              onClick={() => {
                setKind("all");
              }}
            />
            <FilterButton
              label="Chat"
              active={kindFilter === "foreground"}
              disabled={isBusy}
              onClick={() => {
                setKind("foreground");
              }}
            />
            <FilterButton
              label="Scheduled"
              active={kindFilter === "scheduled"}
              disabled={isBusy}
              onClick={() => {
                setKind("scheduled");
              }}
            />
          </Flex>

          {errorMessage ? (
            <Text size="2" color="red">
              {errorMessage}
            </Text>
          ) : null}

          {isLoading && tasks.length === 0 ? (
            <Text size="2" color="gray">
              Loading…
            </Text>
          ) : null}

          {!isLoading && tasks.length === 0 ? (
            <Text size="2" color="gray">
              No tasks yet. Chat turns appear here after they run.
            </Text>
          ) : null}

          {!isLoading && tasks.length > 0 && filteredTasks.length === 0 ? (
            <Text size="2" color="gray">
              {hasFilters
                ? "No tasks match the current filters."
                : "No tasks to show."}
            </Text>
          ) : null}

          <ScrollArea type="auto" style={{ maxHeight: "14rem" }}>
            <Flex direction="column" gap="2" pr="2">
              {filteredTasks.map((task) => (
                <TaskRow
                  key={task.id}
                  task={task}
                  active={selected?.id === task.id}
                  disabled={isBusy}
                  onSelect={() => {
                    void selectTask(task.id);
                  }}
                />
              ))}
            </Flex>
          </ScrollArea>

          {selected ? (
            <Flex
              direction="column"
              gap="2"
              p="3"
              style={{
                border: "1px solid var(--gray-a5)",
                borderRadius: "var(--radius-3)",
              }}
            >
              {selected.status === "waitingAuth" && selected.pendingApproval ? (
                <Flex direction="column" gap="2">
                  <Text size="2" weight="medium" color="orange">
                    Waiting for approval
                  </Text>
                  <Text size="2" style={{ whiteSpace: "pre-wrap" }}>
                    {selected.pendingApproval.prompt}
                  </Text>
                  <Flex gap="2">
                    <Button
                      size="2"
                      disabled={isBusy}
                      onClick={() => {
                        void respondTask(selected.id, true);
                      }}
                    >
                      Allow
                    </Button>
                    <Button
                      size="2"
                      color="red"
                      variant="soft"
                      disabled={isBusy}
                      onClick={() => {
                        void respondTask(selected.id, false);
                      }}
                    >
                      Deny
                    </Button>
                  </Flex>
                </Flex>
              ) : null}

              {selected.status === "paused" && selected.pendingApproval ? (
                <Text size="2" color="orange">
                  Approved offline — Resume will call{" "}
                  {selected.pendingApproval.toolId} with the stored arguments.
                </Text>
              ) : null}

              <Text size="2" weight="medium">
                Steps
              </Text>
              {selected.steps.length === 0 ? (
                <Text size="2" color="gray">
                  No tool steps recorded.
                </Text>
              ) : (
                selected.steps.map((step) => (
                  <Text key={step.id} size="2">
                    {step.success ? "✓" : "✗"} {step.summary}
                    {step.path ? ` (${step.path})` : ""}
                  </Text>
                ))
              )}
              {selected.lastError ? (
                <Text size="2" color="red">
                  {selected.lastError}
                </Text>
              ) : null}
            </Flex>
          ) : null}

          <Flex justify="end">
            <Dialog.Close>
              <Button variant="soft">Close</Button>
            </Dialog.Close>
          </Flex>
        </Flex>
      </Dialog.Content>
    </Dialog.Root>
  );
}
