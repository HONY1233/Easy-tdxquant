// 备份与恢复：文件落在数据库同级的 backups/，恢复前后端强制拍一张快照。
// 列表不做本地缓存合并，创建/恢复成功后直接失效重取。
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { get, post } from "@/lib/api-client";
import { notify } from "@/components/toast";
import type { BackupCreated, BackupList, RestoreResult } from "@/lib/types";

export function useBackups() {
  return useQuery({
    queryKey: ["backups"],
    queryFn: () => get<BackupList>("/api/backups"),
    staleTime: 10_000,
  });
}

export function useCreateBackup() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (name: string) =>
      post<BackupCreated>("/api/backup", name.trim() ? { name: name.trim() } : {}),
    onSuccess: (created) => {
      queryClient.invalidateQueries({ queryKey: ["backups"] });
      notify(`已创建备份 ${created.name}`, "ok");
    },
  });
}

export function useRestoreBackup() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (file: string) => post<RestoreResult>("/api/restore", { file }),
    onSuccess: (result) => {
      queryClient.invalidateQueries();
      notify(`已恢复 ${result.restored}，建议重启控制台`, "ok");
    },
  });
}
