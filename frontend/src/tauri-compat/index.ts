export { ConfigManager } from './configmanager';
export * from './models';
export type {
  BackupHistoryItem,
  BackupHistoryQueryOptions,
  BackupHistoryResponse,
  BackupRunItemsQueryOptions,
  BackupRunItemsResponse,
  BackupRunSummary,
} from '../types/history';

export type {
  AlbumSyncPhase,
  AlbumSyncProgress,
  AlbumSyncResult,
  TrackedAlbum,
} from '../types/albums';

export type {
  DownloadedUpdateInfo,
  UpdateDownloadPhase,
  UpdateDownloadProgress,
  UpdateInstallAction,
  UpdateInstallResult,
  UpdateReleaseInfo,
} from '../types/updater';

export type {
  FreeUpSpaceResult,
  HashCacheEntry,
  HashCacheSearchResult,
  ReclaimableFile,
  ReclaimableSpaceScan,
} from '../types/cache';

export type {
  DiagnosticCheckResult,
  DiagnosticsReport,
  DiagnosticStatus,
} from '../types/diagnostics';
