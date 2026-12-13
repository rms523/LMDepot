import type {
  AppSettings,
  BackupDrive,
  DashboardStats,
  DeleteScope,
  FsListResponse,
  HealthResponse,
  ImportFromDriveResult,
  JobProgressEvent,
  JobRecord,
  MachineRecord,
  ModelRecord,
  ModelWithBackups,
  RunningAppsCheck,
} from "../types";

async function apiRequest<T>(path: string, init?: RequestInit): Promise<T> {
  const headers: Record<string, string> = {
    ...(init?.headers as Record<string, string> | undefined),
  };
  if (init?.body && !headers["Content-Type"]) {
    headers["Content-Type"] = "application/json";
  }

  const res = await fetch(path, { ...init, headers });
  if (!res.ok) {
    let msg = `Request failed (${res.status})`;
    try {
      const data = await res.json();
      if (data && typeof data.error === "string") {
        msg = data.error;
      }
    } catch {
      const text = await res.text().catch(() => "");
      if (text) msg = text;
    }
    throw new Error(msg);
  }
  if (res.status === 204) {
    return undefined as T;
  }
  return res.json() as Promise<T>;
}

export async function getHealth(): Promise<HealthResponse> {
  return apiRequest("/api/health");
}

export async function getDashboardStats(): Promise<DashboardStats> {
  return apiRequest("/api/dashboard");
}

export async function listModels(
  source?: string,
  machineId?: string
): Promise<ModelWithBackups[]> {
  const params = new URLSearchParams();
  if (source) params.set("source", source);
  if (machineId) params.set("machine_id", machineId);
  const qs = params.toString();
  return apiRequest(`/api/models${qs ? `?${qs}` : ""}`);
}

export async function getModel(modelId: string): Promise<ModelWithBackups | null> {
  const params = new URLSearchParams({ id: modelId });
  return apiRequest(`/api/model?${params.toString()}`);
}

export async function rescanModels(localOnly = false): Promise<ModelRecord[]> {
  const qs = localOnly ? "?local_only=true" : "";
  return apiRequest(`/api/models/rescan${qs}`, { method: "POST" });
}

export async function getSettings(): Promise<AppSettings> {
  return apiRequest("/api/settings");
}

export async function saveSettings(settings: AppSettings): Promise<void> {
  return apiRequest("/api/settings", {
    method: "PUT",
    body: JSON.stringify(settings),
  });
}

export async function checkRunningApps(): Promise<RunningAppsCheck> {
  return apiRequest("/api/apps");
}

export async function listBackupDrives(): Promise<BackupDrive[]> {
  return apiRequest("/api/drives");
}

export async function addBackupDrive(
  label: string,
  rootPath: string,
  isDefault: boolean
): Promise<BackupDrive> {
  return apiRequest("/api/drives", {
    method: "POST",
    body: JSON.stringify({ label, root_path: rootPath, is_default: isDefault }),
  });
}

export async function removeBackupDrive(driveId: string): Promise<void> {
  return apiRequest(`/api/drives/${encodeURIComponent(driveId)}`, {
    method: "DELETE",
  });
}

export async function importFromBackupDrive(
  driveId?: string
): Promise<ImportFromDriveResult> {
  return apiRequest("/api/drives/import", {
    method: "POST",
    body: JSON.stringify({ drive_id: driveId ?? null }),
  });
}

export async function listJobs(limit = 50): Promise<JobRecord[]> {
  return apiRequest(`/api/jobs?limit=${encodeURIComponent(String(limit))}`);
}

export async function getJob(jobId: string): Promise<JobRecord | null> {
  return apiRequest(`/api/jobs/${encodeURIComponent(jobId)}`);
}

export async function cancelJob(jobId: string): Promise<void> {
  return apiRequest(`/api/jobs/${encodeURIComponent(jobId)}/cancel`, {
    method: "POST",
  });
}

export async function startBackup(modelId: string, driveId: string): Promise<string> {
  return apiRequest("/api/operations/backup", {
    method: "POST",
    body: JSON.stringify({ model_id: modelId, drive_id: driveId }),
  });
}

export async function startSync(modelId: string, driveId: string): Promise<string> {
  return apiRequest("/api/operations/sync", {
    method: "POST",
    body: JSON.stringify({ model_id: modelId, drive_id: driveId }),
  });
}

export async function startBackupAll(driveId: string): Promise<string> {
  return apiRequest("/api/operations/backup-all", {
    method: "POST",
    body: JSON.stringify({ drive_id: driveId }),
  });
}

export async function startSyncAll(driveId: string): Promise<string> {
  return apiRequest("/api/operations/sync-all", {
    method: "POST",
    body: JSON.stringify({ drive_id: driveId }),
  });
}

export async function startRestoreAll(driveId: string): Promise<string> {
  return apiRequest("/api/operations/restore-all", {
    method: "POST",
    body: JSON.stringify({ drive_id: driveId }),
  });
}

export async function startRestore(
  modelId: string,
  driveId: string,
  targetPath?: string
): Promise<string> {
  return apiRequest("/api/operations/restore", {
    method: "POST",
    body: JSON.stringify({
      model_id: modelId,
      drive_id: driveId,
      target_path: targetPath ?? null,
    }),
  });
}

export async function startDelete(
  modelId: string,
  scope: DeleteScope,
  driveId?: string
): Promise<string> {
  return apiRequest("/api/operations/delete", {
    method: "POST",
    body: JSON.stringify({
      model_id: modelId,
      drive_id: driveId ?? null,
      scope,
    }),
  });
}

export async function startOffload(modelId: string, driveId: string): Promise<string> {
  return apiRequest("/api/operations/offload", {
    method: "POST",
    body: JSON.stringify({ model_id: modelId, drive_id: driveId }),
  });
}

export async function reverseOffload(modelId: string, driveId: string): Promise<string> {
  return apiRequest("/api/operations/reverse-offload", {
    method: "POST",
    body: JSON.stringify({ model_id: modelId, drive_id: driveId }),
  });
}

// --- Multi-machine API ---

export async function listMachines(): Promise<MachineRecord[]> {
  return apiRequest("/api/machines");
}

export async function addMachine(
  name: string,
  endpointUrl: string,
  authToken?: string
): Promise<MachineRecord> {
  return apiRequest("/api/machines", {
    method: "POST",
    body: JSON.stringify({
      name,
      endpoint_url: endpointUrl,
      auth_token: authToken?.trim() || null,
    }),
  });
}

export async function removeMachine(machineId: string): Promise<void> {
  return apiRequest(`/api/machines/${encodeURIComponent(machineId)}`, {
    method: "DELETE",
  });
}

export async function testMachine(machineId: string): Promise<HealthResponse> {
  return apiRequest(`/api/machines/${encodeURIComponent(machineId)}/test`, {
    method: "POST",
  });
}

export async function scanMachine(machineId: string): Promise<ModelRecord[]> {
  return apiRequest(`/api/machines/${encodeURIComponent(machineId)}/scan`, {
    method: "POST",
  });
}

// --- Server-side directory browser ---

export async function listFsDirectory(path?: string): Promise<FsListResponse> {
  const qs = path ? `?path=${encodeURIComponent(path)}` : "";
  return apiRequest(`/api/fs/list${qs}`);
}

// --- Server-Sent Events (SSE) for real-time job progress ---

export function onJobProgress(callback: (event: JobProgressEvent) => void): () => void {
  const source = new EventSource("/api/events");
  const handler = (e: MessageEvent) => {
    try {
      const payload = JSON.parse(e.data) as JobProgressEvent;
      callback(payload);
    } catch {
      /* ignore malformed SSE payload */
    }
  };
  source.addEventListener("job-progress", handler);
  return () => {
    source.removeEventListener("job-progress", handler);
    source.close();
  };
}

export function formatBytes(bytes: number): string {
  if (bytes === 0) return "0 B";
  const k = 1024;
  const sizes = ["B", "KB", "MB", "GB", "TB"];
  const i = Math.floor(Math.log(bytes) / Math.log(k));
  return `${(bytes / Math.pow(k, i)).toFixed(1)} ${sizes[i]}`;
}

export function formatDate(iso: string | null | undefined): string {
  if (!iso) return "—";
  return new Date(iso).toLocaleString();
}
