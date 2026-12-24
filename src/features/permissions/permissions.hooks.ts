import { useCallback, useEffect, useState } from "react";

import {
  grantDirectory,
  listGrants,
  pickDirectory,
  revokeGrant,
} from "./permissions.services";
import type { DirectoryGrant, FsOperation } from "../../shared/contracts";

export function useDirectoryPermissions() {
  const [grants, setGrants] = useState<DirectoryGrant[]>([]);
  const [isLoading, setIsLoading] = useState(true);
  const [isBusy, setIsBusy] = useState(false);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    setErrorMessage(null);
    try {
      const next = await listGrants();
      setGrants(next.filter((grant) => grant.effect === "allow"));
    } catch (error) {
      setErrorMessage(
        error instanceof Error ? error.message : "Failed to load directory grants",
      );
    } finally {
      setIsLoading(false);
    }
  }, []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const addDirectory = useCallback(
    async (operation: FsOperation) => {
      setErrorMessage(null);
      setIsBusy(true);
      try {
        const path = await pickDirectory(operation);
        if (path === null) {
          return;
        }
        await grantDirectory({ path, operation });
        await refresh();
      } catch (error) {
        setErrorMessage(
          error instanceof Error
            ? error.message
            : `Failed to grant ${operation} access`,
        );
      } finally {
        setIsBusy(false);
      }
    },
    [refresh],
  );

  const removeGrant = useCallback(
    async (id: string) => {
      setErrorMessage(null);
      setIsBusy(true);
      try {
        await revokeGrant({ id });
        await refresh();
      } catch (error) {
        setErrorMessage(
          error instanceof Error
            ? error.message
            : "Failed to revoke directory access",
        );
      } finally {
        setIsBusy(false);
      }
    },
    [refresh],
  );

  return {
    grants,
    isLoading,
    isBusy,
    errorMessage,
    addDirectory,
    removeGrant,
    refresh,
  };
}
