// Tauri-backed implementation of ConfigManager maintaining exact signatures and return types

import { Events, hasTauri, tauriInvoke } from './wails-runtime';
import * as $models from '../../bindings/app/core/models';
import type {
  BackupHistoryItem,
  BackupHistoryQueryOptions,
  BackupHistoryResponse,
  BackupRunItemsQueryOptions,
  BackupRunItemsResponse,
  BackupRunSummary,
} from '../types/history';
import type {
  AlbumSyncProgress,
  AlbumSyncResult,
  TrackedAlbum,
} from '../types/albums';
import type {
  DownloadedUpdateInfo,
  UpdateDownloadProgress,
  UpdateInstallResult,
  UpdateReleaseInfo,
} from '../types/updater';
import type {
  FreeUpSpaceResult,
  HashCacheEntry,
  HashCacheSearchResult,
  ReclaimableFile,
  ReclaimableSpaceScan,
} from '../types/cache';
import type {
  DiagnosticCheckResult,
  DiagnosticsReport,
  DiagnosticStatus,
} from '../types/diagnostics';

export type {
  AlbumSyncProgress,
  AlbumSyncResult,
  BackupHistoryItem,
  BackupHistoryQueryOptions,
  BackupHistoryResponse,
  BackupRunItemsQueryOptions,
  BackupRunItemsResponse,
  BackupRunSummary,
  DiagnosticCheckResult,
  DiagnosticsReport,
  DiagnosticStatus,
  DownloadedUpdateInfo,
  FreeUpSpaceResult,
  HashCacheEntry,
  HashCacheSearchResult,
  ReclaimableFile,
  ReclaimableSpaceScan,
  TrackedAlbum,
  UpdateDownloadProgress,
  UpdateInstallResult,
  UpdateReleaseInfo,
};

let mockContextMenuEnabled = false;
let mockAlbumSyncCancelled = false;
let mockUpdateDownloadCancelled = false;
let mockOnboardingCompleted =
  typeof localStorage !== 'undefined' && localStorage.getItem('lumen_onboarding_completed') === 'true';
let mockTimestampSource: 'auto_metadata' | 'filename_only' | 'file_mtime' = 'auto_metadata';
let mockTrashOnDelete = true;

function parseMockAlbumKey(input: string): string {
  const trimmed = input.trim();
  if (!trimmed) {
    throw new Error('Album link or key cannot be empty.');
  }
  const idx = trimmed.indexOf('AF1Qip');
  if (idx !== -1) {
    const key = trimmed.slice(idx).split(/[?#/&\s]/)[0];
    if (key.length > 6) return key;
  }
  if (trimmed.startsWith('http://') || trimmed.startsWith('https://')) {
    throw new Error('Invalid Google Photos album link: no AF1Qip album key found.');
  }
  throw new Error('Please paste a Google Photos album link or an album key starting with AF1Qip.');
}

const MOCK_RELEASE_NOTES = `### What's New
- **Material 3 Expressive Redesign**: Genuine \`md3e-web\` shapes and components, expressive color scheme, live Matugen wallpaper theme sync on Linux, and responsive layouts.
- **Guided First-Run Onboarding**: Step-by-step setup for signing in with Google, upload quality, your first backup folder, and background folder watching.
- **Persistent Backup Activity History**: Local SQLite history with per-file inspection, status filtering, file-manager reveal, and run or single-file retry.
- **Tracked Albums & Existing-Photo Sync**: Track Google Photos albums by pasted share link or album key, link them to watched folders, and attach already-cached local photos with zero re-upload.
- **Free Up Space, Hash Cache Inspector & System Diagnostics**: Cloud-verified Trash reclamation for backed-up duplicates, per-account SHA-1 hash cache tools, and built-in health diagnostics.
- **Per-Folder Filters, OS Integration & Verified Updates**: Media filters, size and glob rules, metadata timestamp priority, file-manager send-to action, SHA-256 verified in-app updater, and live tray progress.`;

export const ConfigManager = {
  async AddCredentials(newAuthString: string): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('add_credentials', { newAuthString });
    }
  },

  async AddGoogleAccount(oauthToken: string): Promise<string> {
    if (hasTauri()) {
      return tauriInvoke('add_google_account', { oauthToken });
    }
    return 'mock@example.com';
  },

  async AddRecentAlbum(name: string): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('add_recent_album', { name });
    }
  },

  async AddTokenBindingAliasFromADB(email: string): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('add_token_binding_alias_from_adb', { email });
    }
  },

  async AddWatchedFolder(folder: string): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('add_watched_folder', { folder });
    }
    const { mockState, mockWatchedFolderConfigs } = await import('../utils/mockMode');
    if (mockState.enabled && folder.trim()) {
      const cleaned = folder.trim();
      if (!mockWatchedFolderConfigs.some((c) => c.path === cleaned)) {
        mockWatchedFolderConfigs.push(
          new $models.WatchedFolderConfig({
            path: cleaned,
            accountEmail: mockState.account || '',
            enabled: true,
            includeSubfolders: false,
            albumMode: 'none',
            albumNameOrKey: '',
          }),
        );
      }
    }
  },

  async AddWatchedFolderWithAccount(folder: string, accountEmail: string): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('add_watched_folder_with_account', { folder, accountEmail });
    }
  },

  async CancelBrowserSignIn(): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('cancel_browser_sign_in');
    }
  },

  async CancelScan(): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('cancel_scan');
    }
  },

  async CheckForUpdates(manual: boolean): Promise<$models.UpdateInfo> {
    if (hasTauri()) {
      const res = await tauriInvoke('check_for_updates', { manual });
      return $models.UpdateInfo.createFrom(res);
    }
    const fallbackVer = import.meta.env.DEV ? '2.2.1-dev' : '2.2.1';
    return new $models.UpdateInfo({
      currentVersion: fallbackVer,
      latestVersion: '2.2.1',
      hasUpdate: false,
      releaseUrl: 'https://github.com/Reiux/Lumen/releases/latest',
      releaseNotes: '',
      publishedAt: new Date().toISOString(),
      checkedAt: new Date().toISOString(),
    });
  },

  async CheckForUpdatesWithRedirectURL(redirectURL: string, manual: boolean): Promise<$models.UpdateInfo> {
    if (hasTauri()) {
      const res = await tauriInvoke('check_for_updates_with_redirect_url', { redirectUrl: redirectURL, manual });
      return $models.UpdateInfo.createFrom(res);
    }
    return this.CheckForUpdates(manual);
  },

  async ClearHashCache(): Promise<number> {
    if (hasTauri()) {
      return (await tauriInvoke<number>('clear_hash_cache')) || 0;
    }
    const { clearMockHashEntries, mockState } = await import('../utils/mockMode');
    return mockState.enabled ? clearMockHashEntries() : clearMockHashEntries();
  },

  async ClearLogEntries(): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('clear_log_entries');
    }
  },

  async ClearProblemLogs(): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('clear_problem_logs');
    }
    const { mockProblems, mockState } = await import('../utils/mockMode');
    if (mockState.enabled) {
      mockProblems.splice(0, mockProblems.length);
    }
  },

  async CountFolderBacklog(folder: string): Promise<number> {
    if (hasTauri()) {
      return (await tauriInvoke<number>('count_folder_backlog', { folder })) || 0;
    }
    return 0;
  },

  async CredentialNeedsTokenBinding(authString: string): Promise<boolean> {
    if (hasTauri()) {
      return (await tauriInvoke<boolean>('credential_needs_token_binding', { authString })) || false;
    }
    return false;
  },

  async ExportLogs(format: string): Promise<string> {
    if (hasTauri()) {
      return (await tauriInvoke<string>('export_logs', { format })) || '';
    }
    return '';
  },

  async GetAccountBlockedState(email: string): Promise<$models.AccountBlockedEvent | null> {
    if (hasTauri()) {
      const res = await tauriInvoke('get_account_blocked_state', { email });
      return res ? $models.AccountBlockedEvent.createFrom(res) : null;
    }
    return null;
  },

  async GetAccountForPath(filePath: string): Promise<string> {
    if (hasTauri()) {
      return (await tauriInvoke<string>('get_account_for_path', { filePath })) || '';
    }
    return '';
  },

  async GetAccounts(): Promise<$models.AccountsState> {
    if (hasTauri()) {
      const res = await tauriInvoke('get_accounts');
      return $models.AccountsState.createFrom(res);
    }
    const { mockState } = await import('../utils/mockMode');
    if (mockState.enabled) {
      return new $models.AccountsState({
        accounts: mockState.accounts.map((email) => new $models.AccountSummary({ email, needsTokenBinding: false })),
        selected: mockState.account,
      });
    }
    return new $models.AccountsState({ accounts: [], selected: '' });
  },

  async GetAlbumAutoMode(): Promise<boolean> {
    if (hasTauri()) {
      return (await tauriInvoke<boolean>('get_album_auto_mode')) || false;
    }
    return false;
  },

  async GetAlbumName(): Promise<string> {
    if (hasTauri()) {
      return (await tauriInvoke<string>('get_album_name')) || '';
    }
    return '';
  },

  async GetAlbumNickname(account: string, key: string): Promise<string> {
    if (hasTauri()) {
      return (await tauriInvoke<string>('get_album_nickname', { account, key })) || '';
    }
    return '';
  },

  async GetAlbumNicknames(account: string): Promise<{ [_ in string]?: string }> {
    if (hasTauri()) {
      return (await tauriInvoke<{ [_ in string]?: string }>('get_album_nicknames', { account })) || {};
    }
    const { mockTrackedAlbums } = await import('../utils/mockMode');
    const out: Record<string, string> = {};
    for (const a of mockTrackedAlbums) {
      if (!account || a.accountEmail.toLowerCase() === account.toLowerCase()) {
        out[a.albumKey] = a.name;
      }
    }
    return out;
  },

  async GetAppVersion(): Promise<string> {
    const fallbackVer = import.meta.env.DEV ? '2.2.1-dev' : '2.2.1';
    if (hasTauri()) {
      return (await tauriInvoke<string>('get_app_version')) || fallbackVer;
    }
    return fallbackVer;
  },

  async GetAutoCheckUpdates(): Promise<boolean> {
    if (hasTauri()) {
      return (await tauriInvoke<boolean>('get_auto_check_updates')) || false;
    }
    return false;
  },

  async GetExcludePattern(): Promise<string> {
    if (hasTauri()) {
      return (await tauriInvoke<string>('get_exclude_pattern')) || '';
    }
    return '';
  },

  async GetHashCacheCount(): Promise<number> {
    if (hasTauri()) {
      return (await tauriInvoke<number>('get_hash_cache_count')) || 0;
    }
    const { mockHashEntries, mockState } = await import('../utils/mockMode');
    return mockState.enabled ? mockHashEntries.length : 0;
  },

  async GetInotifyError(): Promise<string> {
    if (hasTauri()) {
      return (await tauriInvoke<string>('get_inotify_error')) || '';
    }
    return '';
  },

  async GetLastUpdateCheck(): Promise<number> {
    if (hasTauri()) {
      return (await tauriInvoke<number>('get_last_update_check')) || 0;
    }
    return 0;
  },

  async GetLogEntries(limit: number, levelFilter: string): Promise<$models.LogEntry[]> {
    if (hasTauri()) {
      const res = await tauriInvoke<unknown[]>('get_log_entries', { limit, levelFilter });
      return (res || []).map((e) => $models.LogEntry.createFrom(e));
    }
    return [];
  },

  async GetProblemLogs(): Promise<$models.LogEntry[]> {
    if (hasTauri()) {
      const res = await tauriInvoke<unknown[]>('get_problem_logs');
      return (res || []).map((e) => $models.LogEntry.createFrom(e));
    }
    const { mockProblems, mockState } = await import('../utils/mockMode');
    return mockState.enabled ? [...mockProblems] : [];
  },

  async GetRecentAlbums(): Promise<string[]> {
    if (hasTauri()) {
      return (await tauriInvoke<string[]>('get_recent_albums')) || [];
    }
    return [];
  },

  async GetReleaseNotes(tag: string): Promise<string> {
    if (hasTauri()) {
      return (await tauriInvoke<string>('get_release_notes', { tag })) || '';
    }
    return `## Lumen v${tag.replace(/^v/i, '')}\n\n${MOCK_RELEASE_NOTES}`;
  },

  async GetSettings(): Promise<$models.Preferences> {
    if (hasTauri()) {
      const res = await tauriInvoke('get_settings');
      return $models.Preferences.createFrom(res);
    }
    return new $models.Preferences({
      onboardingCompleted: mockOnboardingCompleted,
      timestampSource: mockTimestampSource,
      trashOnDelete: mockTrashOnDelete,
    });
  },

  async GetSupportedBrowserName(): Promise<string> {
    if (hasTauri()) {
      return (await tauriInvoke<string>('get_supported_browser_name')) || 'Google Chrome';
    }
    return 'Google Chrome';
  },

  async GetWatchedFolderConfigForPath(filePath: string): Promise<$models.WatchedFolderConfig | null> {
    if (hasTauri()) {
      const res = await tauriInvoke('get_watched_folder_config_for_path', { filePath });
      return res ? $models.WatchedFolderConfig.createFrom(res) : null;
    }
    return null;
  },

  async GetWatchedFolderConfigs(): Promise<$models.WatchedFolderConfig[]> {
    if (hasTauri()) {
      const res = await tauriInvoke<unknown[]>('get_watched_folder_configs');
      return (res || []).map((c) => $models.WatchedFolderConfig.createFrom(c));
    }
    const { mockState, mockWatchedFolderConfigs } = await import('../utils/mockMode');
    return mockState.enabled ? mockWatchedFolderConfigs.map((c) => new $models.WatchedFolderConfig(c)) : [];
  },

  async GetWatchedFolders(): Promise<string[]> {
    if (hasTauri()) {
      return (await tauriInvoke<string[]>('get_watched_folders')) || [];
    }
    const { mockState, mockWatchedFolderConfigs } = await import('../utils/mockMode');
    return mockState.enabled ? mockWatchedFolderConfigs.map((c) => c.path) : [];
  },

  async HasBattery(): Promise<boolean> {
    if (hasTauri()) {
      return (await tauriInvoke<boolean>('has_battery')) || false;
    }
    return false;
  },

  async HasSupportedBrowser(): Promise<boolean> {
    if (hasTauri()) {
      return (await tauriInvoke<boolean>('has_supported_browser')) || false;
    }
    return true;
  },

  async IsAccountRiskAcknowledged(): Promise<boolean> {
    if (hasTauri()) {
      return (await tauriInvoke<boolean>('is_account_risk_acknowledged')) || false;
    }
    return true;
  },

  async IsDebugBuild(): Promise<boolean> {
    if (hasTauri()) {
      return (await tauriInvoke<boolean>('is_debug_build')) || false;
    }
    return false;
  },

  async OpenDevTools(): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('open_devtools');
    }
  },

  async ToggleDevTools(): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('toggle_devtools');
    }
  },

  async IsTrayAvailable(): Promise<boolean> {
    if (hasTauri()) {
      return (await tauriInvoke<boolean>('is_tray_available')) || false;
    }
    return true;
  },

  async PickUploadFiles(): Promise<string[]> {
    if (hasTauri()) {
      return (await tauriInvoke<string[]>('pick_upload_files')) || [];
    }
    return [];
  },

  async PickUploadFolder(): Promise<string> {
    if (hasTauri()) {
      return (await tauriInvoke<string>('pick_upload_folder')) || '';
    }
    return '';
  },

  async PickWatchedFolder(): Promise<string> {
    if (hasTauri()) {
      return (await tauriInvoke<string>('pick_watched_folder')) || '';
    }
    return '';
  },

  async RemoveCredentials(email: string): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('remove_credentials', { email });
    }
  },

  async RemoveRecentAlbum(name: string): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('remove_recent_album', { name });
    }
  },

  async RemoveWatchedFolder(folder: string): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('remove_watched_folder', { folder });
    }
    const { mockState, mockWatchedFolderConfigs } = await import('../utils/mockMode');
    if (mockState.enabled) {
      const idx = mockWatchedFolderConfigs.findIndex((c) => c.path === folder);
      if (idx !== -1) mockWatchedFolderConfigs.splice(idx, 1);
    }
  },

  async SetAccountRiskAcknowledged(acknowledged: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_account_risk_acknowledged', { acknowledged });
    }
  },

  async SetAlbumAutoMode(autoMode: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_album_auto_mode', { autoMode });
    }
  },

  async SetAlbumName(albumName: string): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_album_name', { albumName });
    }
  },

  async SetAlbumNickname(account: string, key: string, nickname: string): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_album_nickname', { account, key, nickname });
    }
    const { mockTrackedAlbums } = await import('../utils/mockMode');
    const cleanKey = key.trim();
    const cleanName = nickname.trim() || cleanKey;
    const target = mockTrackedAlbums.find(
      (a) => a.albumKey === cleanKey && (!account || a.accountEmail.toLowerCase() === account.toLowerCase()),
    );
    if (target) {
      target.name = cleanName;
    }
  },

  async SetAutoCheckUpdates(enabled: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_auto_check_updates', { enabled });
    }
  },

  async SetDeleteFromHost(deleteFromHost: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_delete_from_host', { deleteFromHost });
    }
  },

  async GetTrashOnDelete(): Promise<boolean> {
    if (hasTauri()) {
      const res = await tauriInvoke<boolean>('get_trash_on_delete');
      return res ?? true;
    }
    return mockTrashOnDelete;
  },

  async SetTrashOnDelete(enabled: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_trash_on_delete', { enabled });
    }
    mockTrashOnDelete = enabled;
  },

  async SetDisableUnsupportedFilesFilter(disableUnsupportedFilesFilter: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_disable_unsupported_files_filter', { disableUnsupportedFilesFilter });
    }
  },

  async SetExcludePattern(pattern: string): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_exclude_pattern', { pattern });
    }
  },

  async SetForceUpload(forceUpload: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_force_upload', { forceUpload });
    }
  },

  async SetLastUpdateCheck(timestamp: number): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_last_update_check', { timestamp });
    }
  },

  async SetMinimizeToTray(v: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_minimize_to_tray', { v });
    }
  },

  async GetLaunchOnStartup(): Promise<boolean> {
    if (hasTauri()) {
      return tauriInvoke('get_launch_on_startup');
    }
    return false;
  },

  async SetLaunchOnStartup(v: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_launch_on_startup', { v });
    }
  },

  async SetLaunchOnStartupMinimized(v: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_launch_on_startup_minimized', { v });
    }
  },

  async SetNotifyOnComplete(v: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_notify_on_complete', { v });
    }
  },

  async SetPairLivePhotos(pairLivePhotos: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_pair_live_photos', { pairLivePhotos });
    }
  },

  async SetProxy(proxy: string): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_proxy', { proxy });
    }
  },

  async SetRecursive(recursive: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_recursive', { recursive });
    }
  },

  async SetSaver(saver: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_saver', { saver });
    }
  },

  async SetSelected(email: string): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_selected', { email });
    }
  },

  async SetSetDateFromFilename(v: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_set_date_from_filename', { v });
    }
  },

  async SetScheduleEnabled(v: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_schedule_enabled', { v });
    }
  },

  async SetScheduleHours(start: number, end: number): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_schedule_hours', { start, end });
    }
  },

  async SetPauseOnBattery(v: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_pause_on_battery', { v });
    }
  },

  async SetLocale(locale: string): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_locale', { locale });
    }
  },

  async SetDryRun(v: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_dry_run', { v });
    }
  },

  async SetSkipIncompleteLivePhotos(skipIncompleteLivePhotos: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_skip_incomplete_live_photos', { skipIncompleteLivePhotos });
    }
  },

  async SetUpdateExistingPhotosToLive(updateExistingPhotosToLive: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_update_existing_photos_to_live', { updateExistingPhotosToLive });
    }
  },

  async SetUploadSpeedLimitKBps(v: number): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_upload_speed_limit_kbps', { v });
    }
  },

  async SetUploadThreads(uploadThreads: number): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_upload_threads', { uploadThreads });
    }
  },

  async SetUseLocalHashCache(v: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_use_local_hash_cache', { v });
    }
  },

  async SetUseQuota(useQuota: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_use_quota', { useQuota });
    }
  },

  async SetWatchFoldersEnabled(v: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_watch_folders_enabled', { v });
    }
  },

  async StartEmbeddedSignIn(): Promise<string> {
    if (hasTauri()) {
      return (await tauriInvoke<string>('start_embedded_sign_in')) || '';
    }
    return 'mock@example.com';
  },

  async StartExternalBrowserSignIn(): Promise<string> {
    if (hasTauri()) {
      return (await tauriInvoke<string>('start_external_browser_sign_in')) || '';
    }
    return 'mock@example.com';
  },

  async StartBrowserSignIn(): Promise<string> {
    if (hasTauri()) {
      return (await tauriInvoke<string>('start_browser_sign_in')) || '';
    }
    return 'mock@example.com';
  },

  async StartBrowserSignInWithOptions(opts: $models.BrowserSignInOptions): Promise<string> {
    if (hasTauri()) {
      return (await tauriInvoke<string>('start_browser_sign_in_with_options', { opts })) || '';
    }
    return 'mock@example.com';
  },

  async StartWatchedFolderUpload(folderPath: string): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('start_watched_folder_upload', { folderPath });
    }
  },

  async UpdateWatchedFolderConfig(cfg: $models.WatchedFolderConfig): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('update_watched_folder_config', { cfg });
    }
    const { mockState, mockWatchedFolderConfigs } = await import('../utils/mockMode');
    if (mockState.enabled) {
      const idx = mockWatchedFolderConfigs.findIndex((c) => c.path === cfg.path);
      if (idx !== -1) {
        mockWatchedFolderConfigs[idx] = new $models.WatchedFolderConfig(cfg);
      }
    }
  },

  async ValidateAndAddCredentials(rawInput: string): Promise<string> {
    if (hasTauri()) {
      return (await tauriInvoke<string>('validate_and_add_credentials', { rawInput })) || '';
    }
    return 'mock@example.com';
  },

  async WasBrowserCloseFailed(): Promise<boolean> {
    if (hasTauri()) {
      return (await tauriInvoke<boolean>('was_browser_close_failed')) || false;
    }
    return false;
  },

  async TakePendingLaunchFiles(): Promise<string[]> {
    if (hasTauri()) {
      return (await tauriInvoke<string[]>('take_pending_launch_files')) || [];
    }
    return [];
  },

  async IsContextMenuSupported(): Promise<boolean> {
    if (hasTauri()) {
      return (await tauriInvoke<boolean>('is_context_menu_supported')) || false;
    }
    return true;
  },

  async GetContextMenuEnabled(): Promise<boolean> {
    if (hasTauri()) {
      return (await tauriInvoke<boolean>('get_context_menu_enabled')) || false;
    }
    return mockContextMenuEnabled;
  },

  async SetContextMenuEnabled(enabled: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_context_menu_enabled', { enabled });
    }
    mockContextMenuEnabled = enabled;
  },

  async GetBackupHistory(opts: BackupHistoryQueryOptions = {}): Promise<BackupHistoryResponse> {
    if (hasTauri()) {
      const res = await tauriInvoke<BackupHistoryResponse>('get_backup_history', {
        limit: opts.limit,
        offset: opts.offset,
        search: opts.search,
        statusFilter: opts.statusFilter,
        accountEmail: opts.accountEmail,
      });
      return res || { runs: [], totalRuns: 0, totalUploaded: 0, totalSkipped: 0, totalFailed: 0 };
    }
    const { mockState, queryMockBackupHistory } = await import('../utils/mockMode');
    return mockState.enabled
      ? queryMockBackupHistory(opts)
      : { runs: [], totalRuns: 0, totalUploaded: 0, totalSkipped: 0, totalFailed: 0 };
  },

  async GetBackupRunItems(
    runId: string,
    opts: BackupRunItemsQueryOptions = {},
  ): Promise<BackupRunItemsResponse> {
    if (hasTauri()) {
      const res = await tauriInvoke<BackupRunItemsResponse>('get_backup_run_items', {
        runId,
        statusFilter: opts.statusFilter,
        search: opts.search,
        limit: opts.limit,
        offset: opts.offset,
      });
      return res || { items: [], totalItems: 0 };
    }
    const { mockState, queryMockBackupRunItems } = await import('../utils/mockMode');
    return mockState.enabled ? queryMockBackupRunItems(runId, opts) : { items: [], totalItems: 0 };
  },

  async DeleteBackupRun(runId: string): Promise<boolean> {
    if (hasTauri()) {
      return (await tauriInvoke<boolean>('delete_backup_run', { runId })) || false;
    }
    const { deleteMockBackupRun, mockState } = await import('../utils/mockMode');
    return mockState.enabled ? deleteMockBackupRun(runId) : false;
  },

  async ClearBackupHistory(): Promise<number> {
    if (hasTauri()) {
      return (await tauriInvoke<number>('clear_backup_history')) || 0;
    }
    const { clearMockBackupHistory, mockState } = await import('../utils/mockMode');
    return mockState.enabled ? clearMockBackupHistory() : 0;
  },

  async RevealInFolder(filePath: string): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('reveal_in_folder', { filePath });
    }
  },

  async RetryRunFailures(runId: string): Promise<number> {
    if (hasTauri()) {
      return (await tauriInvoke<number>('retry_run_failures', { runId })) || 0;
    }
    const { queryMockBackupRunItems } = await import('../utils/mockMode');
    const failed = queryMockBackupRunItems(runId, { statusFilter: 'FAILED' });
    return failed.items.length;
  },

  async RetryHistoryItem(filePath: string, accountEmail?: string): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('retry_history_item', {
        filePath,
        accountEmail: accountEmail || null,
      });
    }
  },

  async GetTrackedAlbums(account?: string): Promise<TrackedAlbum[]> {
    if (hasTauri()) {
      const res = await tauriInvoke<TrackedAlbum[]>('get_tracked_albums', {
        account: account?.trim() ? account.trim() : null,
      });
      return res || [];
    }
    const { mockTrackedAlbums } = await import('../utils/mockMode');
    const filter = account?.trim().toLowerCase();
    const list = filter
      ? mockTrackedAlbums.filter((a) => a.accountEmail.toLowerCase() === filter)
      : mockTrackedAlbums;
    return list.map((a) => ({ ...a }));
  },

  async AddTrackedAlbum(account: string, nameOrKey: string, nickname?: string): Promise<TrackedAlbum> {
    if (hasTauri()) {
      return tauriInvoke<TrackedAlbum>('add_tracked_album', {
        account,
        nameOrKey,
        nickname: nickname?.trim() ? nickname.trim() : null,
      });
    }
    const { mockState, mockTrackedAlbums } = await import('../utils/mockMode');
    const acct = account.trim() || mockState.account || 'clara.oswald@gmail.com';
    const key = parseMockAlbumKey(nameOrKey);
    const displayName = nickname?.trim() || key;
    const now = Math.floor(Date.now() / 1000);
    const existing = mockTrackedAlbums.find(
      (a) => a.albumKey === key && a.accountEmail.toLowerCase() === acct.toLowerCase(),
    );
    if (existing) {
      existing.name = displayName;
      existing.lastUsedAt = now;
      existing.missingOnRemote = false;
      return { ...existing };
    }
    const created: TrackedAlbum = {
      accountEmail: acct,
      name: displayName,
      albumKey: key,
      createdAt: now,
      lastUsedAt: now,
      missingOnRemote: false,
    };
    mockTrackedAlbums.unshift(created);
    return { ...created };
  },

  async RemoveTrackedAlbum(account: string, keyOrName: string): Promise<boolean> {
    if (hasTauri()) {
      return (await tauriInvoke<boolean>('remove_tracked_album', { account, keyOrName })) || false;
    }
    const { mockTrackedAlbums } = await import('../utils/mockMode');
    const target = keyOrName.trim().toLowerCase();
    const acct = account.trim().toLowerCase();
    const idx = mockTrackedAlbums.findIndex(
      (a) =>
        (!acct || a.accountEmail.toLowerCase() === acct) &&
        (a.albumKey.toLowerCase() === target || a.name.toLowerCase() === target),
    );
    if (idx === -1) return false;
    mockTrackedAlbums.splice(idx, 1);
    return true;
  },

  async RelinkAlbum(
    account: string,
    oldKeyOrName: string,
    newKeyOrLink: string,
    newNickname?: string,
  ): Promise<TrackedAlbum> {
    if (hasTauri()) {
      return tauriInvoke<TrackedAlbum>('relink_album', {
        account,
        oldKeyOrName,
        newKeyOrLink,
        newNickname: newNickname?.trim() ? newNickname.trim() : null,
      });
    }
    const { mockState, mockTrackedAlbums, mockWatchedFolderConfigs } = await import('../utils/mockMode');
    const acct = account.trim() || mockState.account || 'clara.oswald@gmail.com';
    const newKey = parseMockAlbumKey(newKeyOrLink);
    const oldTarget = oldKeyOrName.trim().toLowerCase();
    const existing = mockTrackedAlbums.find(
      (a) =>
        a.accountEmail.toLowerCase() === acct.toLowerCase() &&
        (a.albumKey.toLowerCase() === oldTarget || a.name.toLowerCase() === oldTarget),
    );
    const now = Math.floor(Date.now() / 1000);
    if (existing) {
      const oldKey = existing.albumKey;
      existing.albumKey = newKey;
      if (newNickname?.trim()) {
        existing.name = newNickname.trim();
      }
      existing.missingOnRemote = false;
      existing.lastUsedAt = now;
      for (const wf of mockWatchedFolderConfigs) {
        if (wf.albumNameOrKey === oldKey) {
          wf.albumNameOrKey = newKey;
        }
      }
      return { ...existing };
    }
    const created: TrackedAlbum = {
      accountEmail: acct,
      name: newNickname?.trim() || newKey,
      albumKey: newKey,
      createdAt: now,
      lastUsedAt: now,
      missingOnRemote: false,
    };
    mockTrackedAlbums.unshift(created);
    return { ...created };
  },

  async SyncFolderToAlbum(
    folderPath: string,
    albumNameOrKey: string,
    accountEmail?: string,
    includeSubfolders?: boolean,
  ): Promise<AlbumSyncResult> {
    if (hasTauri()) {
      return tauriInvoke<AlbumSyncResult>('sync_folder_to_album', {
        folderPath,
        albumNameOrKey,
        accountEmail: accountEmail?.trim() ? accountEmail.trim() : null,
        includeSubfolders: includeSubfolders ?? null,
      });
    }
    const { mockTrackedAlbums } = await import('../utils/mockMode');
    mockAlbumSyncCancelled = false;
    const resolvedAlbum =
      mockTrackedAlbums.find(
        (a) =>
          a.albumKey === albumNameOrKey ||
          a.name.toLowerCase() === albumNameOrKey.trim().toLowerCase(),
      ) || null;
    const displayAlbumName = resolvedAlbum?.name || albumNameOrKey;
    const emitStep = async (step: AlbumSyncProgress) => {
      await Events.Emit('album-sync:progress', step);
    };
    await emitStep({
      folderPath,
      albumName: displayAlbumName,
      phase: 'scanning',
      scannedFiles: 8,
      totalFiles: 24,
      matchedCached: 0,
      attachedCount: 0,
      currentFile: 'IMG_4021.HEIC',
    });
    await new Promise((r) => setTimeout(r, 140));
    if (mockAlbumSyncCancelled) {
      return {
        folderPath,
        albumName: displayAlbumName,
        resolvedAlbumKey: resolvedAlbum?.albumKey || albumNameOrKey,
        totalScanned: 8,
        matchedCached: 0,
        unmatchedNotUploaded: 0,
        attachedCount: 0,
        cancelled: true,
        missingOnRemote: false,
      };
    }
    await emitStep({
      folderPath,
      albumName: displayAlbumName,
      phase: 'hashing',
      scannedFiles: 24,
      totalFiles: 24,
      matchedCached: 18,
      attachedCount: 0,
      currentFile: 'DSC_8819.JPG',
    });
    await new Promise((r) => setTimeout(r, 140));
    await emitStep({
      folderPath,
      albumName: displayAlbumName,
      phase: 'attaching',
      scannedFiles: 24,
      totalFiles: 24,
      matchedCached: 18,
      attachedCount: 12,
      currentFile: 'VID_1102.MOV',
    });
    await new Promise((r) => setTimeout(r, 120));
    await emitStep({
      folderPath,
      albumName: displayAlbumName,
      phase: 'complete',
      scannedFiles: 24,
      totalFiles: 24,
      matchedCached: 18,
      attachedCount: 18,
      currentFile: '',
    });
    return {
      folderPath,
      albumName: displayAlbumName,
      resolvedAlbumKey: resolvedAlbum?.albumKey || albumNameOrKey,
      totalScanned: 24,
      matchedCached: 18,
      unmatchedNotUploaded: 6,
      attachedCount: 18,
      cancelled: false,
      missingOnRemote: Boolean(resolvedAlbum?.missingOnRemote),
    };
  },

  async CancelAlbumSync(): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('cancel_album_sync');
    }
    mockAlbumSyncCancelled = true;
  },

  async GetLastSeenVersion(): Promise<string> {
    if (hasTauri()) {
      return (await tauriInvoke<string>('get_last_seen_version')) || '';
    }
    if (typeof localStorage !== 'undefined') {
      return localStorage.getItem('lumen_last_seen_version') || '';
    }
    return '';
  },

  async SetLastSeenVersion(version: string): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_last_seen_version', { version });
    }
    if (typeof localStorage !== 'undefined') {
      localStorage.setItem('lumen_last_seen_version', version.trim());
    }
  },

  async GetUpdateReleaseInfo(tag: string): Promise<UpdateReleaseInfo> {
    if (hasTauri()) {
      return tauriInvoke<UpdateReleaseInfo>('get_update_release_info', { tag });
    }
    const cleanTag = tag.startsWith('v') ? tag : `v${tag}`;
    return {
      tag: cleanTag,
      releaseNotes: `## Lumen ${cleanTag}\n\n${MOCK_RELEASE_NOTES}`,
      publishedAt: new Date().toISOString(),
      releaseUrl: `https://github.com/Reiux/Lumen/releases/tag/${cleanTag}`,
      assetName: `Lumen-${cleanTag.replace(/^v/i, '')}-x86_64.AppImage`,
      assetSize: 19_293_798,
      checksumAvailable: true,
      sha256Preview: '8f4c1a9b02e7…3d6e10a4',
      unsupportedReason: null,
    };
  },

  async DownloadUpdate(tag: string): Promise<DownloadedUpdateInfo> {
    if (hasTauri()) {
      return tauriInvoke<DownloadedUpdateInfo>('download_update', { tag });
    }
    mockUpdateDownloadCancelled = false;
    const cleanTag = tag.startsWith('v') ? tag : `v${tag}`;
    const assetName = `Lumen-${cleanTag.replace(/^v/i, '')}-x86_64.AppImage`;
    const totalBytes = 19_293_798;
    const emitProgress = async (p: UpdateDownloadProgress) => {
      await Events.Emit('updater:progress', p);
    };

    const steps = [25, 60, 95];
    for (const pct of steps) {
      if (mockUpdateDownloadCancelled) {
        throw new Error('Update download cancelled.');
      }
      await emitProgress({
        tag: cleanTag,
        assetName,
        phase: 'downloading',
        downloadedBytes: Math.round((totalBytes * pct) / 100),
        totalBytes,
        percent: pct,
        message: null,
      });
      await new Promise((r) => setTimeout(r, 160));
    }

    if (mockUpdateDownloadCancelled) {
      throw new Error('Update download cancelled.');
    }

    await emitProgress({
      tag: cleanTag,
      assetName,
      phase: 'verifying',
      downloadedBytes: totalBytes,
      totalBytes,
      percent: 100,
      message: 'Verifying SHA-256 digest...',
    });
    await new Promise((r) => setTimeout(r, 160));

    const sha256 = '8f4c1a9b02e75c8899a1b2c3d4e5f60718293a4b5c6d7e8f901234563d6e10a4';
    await emitProgress({
      tag: cleanTag,
      assetName,
      phase: 'verified',
      downloadedBytes: totalBytes,
      totalBytes,
      percent: 100,
      message: 'SHA-256 verified',
    });

    return {
      tag: cleanTag,
      assetName,
      sha256,
      bytesDownloaded: totalBytes,
    };
  },

  async CancelUpdateDownload(): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('cancel_update_download');
    }
    mockUpdateDownloadCancelled = true;
  },

  async InstallDownloadedUpdate(): Promise<UpdateInstallResult> {
    if (hasTauri()) {
      return tauriInvoke<UpdateInstallResult>('install_downloaded_update');
    }
    return {
      action: 'restarting',
      shouldExit: false,
      message: 'Update verified and prepared (mock mode).',
      targetPath: '/tmp/Lumen-2.2.1-x86_64.AppImage',
    };
  },

  async ScanReclaimableSpace(
    folderPath: string,
    accountEmail: string,
    includeSubfolders: boolean,
  ): Promise<ReclaimableSpaceScan> {
    if (hasTauri()) {
      return tauriInvoke<ReclaimableSpaceScan>('scan_reclaimable_space', {
        folderPath,
        accountEmail,
        includeSubfolders,
      });
    }
    const { scanMockReclaimableSpace } = await import('../utils/mockMode');
    return scanMockReclaimableSpace(folderPath, accountEmail, includeSubfolders);
  },

  async FreeUpSpace(
    paths: string[],
    accountEmail: string,
    folderPath?: string,
  ): Promise<FreeUpSpaceResult> {
    if (hasTauri()) {
      return tauriInvoke<FreeUpSpaceResult>('free_up_space', {
        paths,
        accountEmail,
        folderPath: folderPath ?? null,
      });
    }
    const { freeUpMockSpace } = await import('../utils/mockMode');
    return freeUpMockSpace(paths, accountEmail, folderPath);
  },

  async SearchHashEntries(
    accountEmail: string,
    query: string,
    limit: number,
    offset: number,
  ): Promise<HashCacheSearchResult> {
    if (hasTauri()) {
      return tauriInvoke<HashCacheSearchResult>('search_hash_entries', {
        accountEmail: accountEmail || null,
        query,
        limit,
        offset,
      });
    }
    const { searchMockHashEntries } = await import('../utils/mockMode');
    return searchMockHashEntries(accountEmail, query, limit, offset);
  },

  async DeleteHashEntries(accountEmail: string, targets: string[]): Promise<number> {
    if (hasTauri()) {
      return (await tauriInvoke<number>('delete_hash_entries', { accountEmail, targets })) || 0;
    }
    const { deleteMockHashEntries } = await import('../utils/mockMode');
    return deleteMockHashEntries(accountEmail, targets);
  },

  async RunDiagnostics(): Promise<DiagnosticsReport> {
    if (hasTauri()) {
      return tauriInvoke<DiagnosticsReport>('run_diagnostics');
    }
    const { runMockDiagnostics } = await import('../utils/mockMode');
    return runMockDiagnostics();
  },

  async FormatDiagnosticsReport(report: DiagnosticsReport): Promise<string> {
    if (hasTauri()) {
      return (await tauriInvoke<string>('format_diagnostics_report', { report })) || '';
    }
    const { formatMockDiagnosticsReport } = await import('../utils/mockMode');
    return formatMockDiagnosticsReport(report);
  },

  async SetOnboardingCompleted(completed: boolean): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_onboarding_completed', { completed });
    }
    mockOnboardingCompleted = completed;
    if (typeof localStorage !== 'undefined') {
      localStorage.setItem('lumen_onboarding_completed', completed ? 'true' : 'false');
    }
  },

  async SetTimestampSource(source: 'auto_metadata' | 'filename_only' | 'file_mtime'): Promise<void> {
    if (hasTauri()) {
      return tauriInvoke('set_timestamp_source', { source });
    }
    mockTimestampSource = source;
  },
};
