export interface BackupRunSummary {
  id: string
  accountEmail: string
  albumName: string
  source: string // "manual" | "watched" | "retry" | "cli"
  status: string // "RUNNING" | "COMPLETED" | "PARTIAL" | "FAILED" | "CANCELLED" | "DRY_RUN"
  totalCount: number
  uploadedCount: number
  skippedCount: number
  failedCount: number
  totalBytes: number
  durationMs: number
  startedAt: string
  startedAtMs: number
  finishedAt: string
  finishedAtMs: number
}

export interface BackupHistoryResponse {
  runs: BackupRunSummary[]
  totalRuns: number
  totalUploaded: number
  totalSkipped: number
  totalFailed: number
}

export interface BackupHistoryItem {
  id: number
  runId: string
  accountEmail: string
  filePath: string
  fileName: string
  status: string // "UPLOADED" | "SKIPPED" | "FAILED"
  mediaKey: string
  errorMessage: string
  skipReason: string
  albumName: string
  sizeBytes: number
  durationMs: number
  timestamp: string
  timestampMs: number
}

export interface BackupRunItemsResponse {
  items: BackupHistoryItem[]
  totalItems: number
}

export interface BackupHistoryQueryOptions {
  limit?: number
  offset?: number
  search?: string
  statusFilter?: string
  accountEmail?: string
}

export interface BackupRunItemsQueryOptions {
  statusFilter?: string
  search?: string
  limit?: number
  offset?: number
}
