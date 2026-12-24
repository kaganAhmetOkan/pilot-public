import { invoke } from "@tauri-apps/api/core";

import type {
  CancelTaskRequest,
  DeleteTaskRequest,
  DeleteTasksResult,
  GetTaskRequest,
  PauseTaskRequest,
  RespondTaskRequest,
  ResumeTaskRequest,
  StoredTask,
} from "../../shared/contracts";

export async function tasksList(): Promise<StoredTask[]> {
  return invoke<StoredTask[]>("tasks_list");
}

export async function tasksGet(request: GetTaskRequest): Promise<StoredTask> {
  return invoke<StoredTask>("tasks_get", { request });
}

export async function tasksCancel(
  request: CancelTaskRequest,
): Promise<StoredTask> {
  return invoke<StoredTask>("tasks_cancel", { request });
}

export async function tasksDelete(request: DeleteTaskRequest): Promise<void> {
  return invoke<void>("tasks_delete", { request });
}

export async function tasksClearFinished(): Promise<DeleteTasksResult> {
  return invoke<DeleteTasksResult>("tasks_clear_finished");
}

export async function tasksDeleteAll(): Promise<DeleteTasksResult> {
  return invoke<DeleteTasksResult>("tasks_delete_all");
}

export async function tasksPause(
  request: PauseTaskRequest,
): Promise<StoredTask> {
  return invoke<StoredTask>("tasks_pause", { request });
}

export async function tasksResume(
  request: ResumeTaskRequest,
): Promise<StoredTask> {
  return invoke<StoredTask>("tasks_resume", { request });
}

export async function tasksRespond(
  request: RespondTaskRequest,
): Promise<StoredTask> {
  return invoke<StoredTask>("tasks_respond", { request });
}
