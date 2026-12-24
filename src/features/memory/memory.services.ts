import { invoke } from "@tauri-apps/api/core";

import type {
  CreateMemoryRequest,
  DeleteMemoryRequest,
  MemoryRecord,
  SearchMemoriesRequest,
  UpdateMemoryRequest,
} from "../../shared/contracts";

export async function memoryList(): Promise<MemoryRecord[]> {
  return invoke<MemoryRecord[]>("memory_list");
}

export async function memoryCreate(
  request: CreateMemoryRequest,
): Promise<MemoryRecord> {
  return invoke<MemoryRecord>("memory_create", { request });
}

export async function memoryUpdate(
  request: UpdateMemoryRequest,
): Promise<MemoryRecord> {
  return invoke<MemoryRecord>("memory_update", { request });
}

export async function memoryDelete(
  request: DeleteMemoryRequest,
): Promise<void> {
  await invoke("memory_delete", { request });
}

export async function memorySearch(
  request: SearchMemoriesRequest,
): Promise<MemoryRecord[]> {
  return invoke<MemoryRecord[]>("memory_search", { request });
}
