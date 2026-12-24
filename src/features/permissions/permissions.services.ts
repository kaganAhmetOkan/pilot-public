import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";

import type {
  DirectoryGrant,
  EvaluatePermissionRequest,
  FsOperation,
  GrantDirectoryRequest,
  PermissionDecision,
  RevokeGrantRequest,
} from "../../shared/contracts";

export async function listGrants(): Promise<DirectoryGrant[]> {
  return invoke<DirectoryGrant[]>("permissions_list_grants");
}

export async function grantDirectory(
  request: GrantDirectoryRequest,
): Promise<DirectoryGrant> {
  return invoke<DirectoryGrant>("permissions_grant_directory", { request });
}

export async function revokeGrant(request: RevokeGrantRequest): Promise<void> {
  await invoke("permissions_revoke_grant", { request });
}

export async function evaluatePermission(
  request: EvaluatePermissionRequest,
): Promise<PermissionDecision> {
  return invoke<PermissionDecision>("permissions_evaluate", { request });
}

/** Opens a native folder picker. Returns null when the user cancels. */
export async function pickDirectory(
  operation: FsOperation,
): Promise<string | null> {
  const title =
    operation === "write"
      ? "Authorize directory for write access"
      : operation === "delete"
        ? "Authorize directory for delete access"
        : "Authorize directory for read access";

  const selected = await open({
    directory: true,
    multiple: false,
    title,
  });

  if (typeof selected === "string") {
    return selected;
  }
  return null;
}
