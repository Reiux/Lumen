import { reactive, ref } from 'vue'
import { uploadManager } from './UploadManager'
import { LogEntry } from '../../bindings/app/core/models'
import { ConfigManager } from '../../bindings/app/core'
import { formatErrorMessage, formatSkipReason, formatThreadMessage } from './statusTranslation'
import type {
  BackupHistoryItem,
  BackupHistoryQueryOptions,
  BackupHistoryResponse,
  BackupRunItemsQueryOptions,
  BackupRunItemsResponse,
  BackupRunSummary,
} from '../types/history'
import type { TrackedAlbum } from '../types/albums'
import type {
  FreeUpSpaceResult,
  HashCacheEntry,
  HashCacheSearchResult,
  ReclaimableFile,
  ReclaimableSpaceScan,
} from '../types/cache'
import type { DiagnosticsReport } from '../types/diagnostics'
import { WatchedFolderConfig } from '../../bindings/app/core/models'

export interface MockState {
  enabled: boolean
  currentView: 'empty' | 'drop' | 'uploading' | 'results' | 'album' | 'indexing'
  account: string
  accounts: string[]
}

export const devOptionsState = reactive({
  unlocked: typeof localStorage !== 'undefined' ? localStorage.getItem('lumen_dev_options') === 'true' : false,
  showMockBar: typeof localStorage !== 'undefined' ? localStorage.getItem('lumen_show_mock_bar') !== 'false' : true,
})

export function setDevOptionsUnlocked(unlocked: boolean) {
  devOptionsState.unlocked = unlocked
  if (typeof localStorage !== 'undefined') {
    localStorage.setItem('lumen_dev_options', unlocked ? 'true' : 'false')
  }
  if (!unlocked) {
    mockState.enabled = false
    if (typeof localStorage !== 'undefined') {
      localStorage.setItem('lumen_mock_active', 'false')
    }
    if (mockProgressInterval) {
      clearInterval(mockProgressInterval)
      mockProgressInterval = null
    }
    uploadManager.state.isUploading = false
    uploadManager.state.scanProgress.isScanning = false
    uploadManager.resetUploadResults()
  }
}

export function setShowMockBar(show: boolean) {
  devOptionsState.showMockBar = show
  if (typeof localStorage !== 'undefined') {
    localStorage.setItem('lumen_show_mock_bar', show ? 'true' : 'false')
  }
}

export interface MockBatchSummary {
  runId: string
  name: string
  timestamp: string
  totalCount: number
  uploadedCount: number
  skippedCount: number
  failedCount: number
  duration: string
  sizeFormatted: string
}

export const mockBatches: MockBatchSummary[] = [
  {
    runId: 'Run 2',
    name: 'Camera Roll 2026',
    timestamp: '10 mins ago',
    totalCount: 48,
    uploadedCount: 42,
    skippedCount: 3,
    failedCount: 3,
    duration: '18s',
    sizeFormatted: '142 MB',
  },
  {
    runId: 'Run 1',
    name: 'Family Vacation',
    timestamp: '2 hours ago',
    totalCount: 140,
    uploadedCount: 128,
    skippedCount: 12,
    failedCount: 0,
    duration: '45s',
    sizeFormatted: '512 MB',
  },
]

export const mockProblems: LogEntry[] = [
  new LogEntry({
    id: 'prob_1',
    timestamp: new Date(Date.now() - 1000 * 60 * 12).toISOString(),
    level: 'ERROR',
    category: 'Upload',
    runId: 'Run 2',
    accountEmail: 'clara.oswald@gmail.com',
    fileName: 'Corrupt_Archive.raw',
    filePath: '/home/user/Pictures/Camera Roll 2026/Corrupt_Archive.raw',
    outcome: 'FAILED',
    reasonCode: 'FILE_UNREADABLE',
    userMessage: 'Unrecognized codec header or invalid EXIF stream.',
    suggestedAction: 'Verify the RAW file is not corrupted and check that your camera format is supported by Google Photos.',
    rawError: 'os error 22: invalid argument during decode',
  }),
  new LogEntry({
    id: 'prob_2',
    timestamp: new Date(Date.now() - 1000 * 60 * 11).toISOString(),
    level: 'ERROR',
    category: 'Upload',
    runId: 'Run 2',
    accountEmail: 'clara.oswald@gmail.com',
    fileName: 'Video_Exceeds_Quota.mp4',
    filePath: '/home/user/Pictures/Camera Roll 2026/Video_Exceeds_Quota.mp4',
    outcome: 'FAILED',
    reasonCode: 'RATE_LIMITED',
    userMessage: 'Google Photos storage quota exceeded for non-saver mode.',
    suggestedAction: 'Switch to Storage Saver quality in Settings or free up Google Drive/Photos storage.',
    rawError: 'HTTP 429 quotaExceeded',
  }),
  new LogEntry({
    id: 'prob_3',
    timestamp: new Date(Date.now() - 1000 * 60 * 10).toISOString(),
    level: 'WARN',
    category: 'Upload',
    runId: 'Run 2',
    accountEmail: 'clara.oswald@gmail.com',
    fileName: 'Locked_File.png',
    filePath: '/home/user/Pictures/Camera Roll 2026/Locked_File.png',
    outcome: 'FAILED',
    reasonCode: 'NETWORK_TIMEOUT',
    userMessage: 'Resource temporarily locked by another local process.',
    suggestedAction: 'Close other applications accessing this file and retry.',
    rawError: 'resource locked (os error 11)',
  }),
]

const nowMs = Date.now()
const tenMinsAgoMs = nowMs - 1000 * 60 * 10
const twoHoursAgoMs = nowMs - 1000 * 60 * 120
const yesterdayMs = nowMs - 1000 * 60 * 60 * 24

export const mockHistoryRuns: BackupRunSummary[] = [
  {
    id: 'Run 2',
    accountEmail: 'clara.oswald@gmail.com',
    albumName: 'Camera Roll 2026',
    source: 'manual',
    status: 'PARTIAL',
    totalCount: 48,
    uploadedCount: 42,
    skippedCount: 3,
    failedCount: 3,
    totalBytes: 148_897_792,
    durationMs: 18_400,
    startedAt: new Date(tenMinsAgoMs - 18_400).toISOString(),
    startedAtMs: tenMinsAgoMs - 18_400,
    finishedAt: new Date(tenMinsAgoMs).toISOString(),
    finishedAtMs: tenMinsAgoMs,
  },
  {
    id: 'Run 1',
    accountEmail: 'clara.oswald@gmail.com',
    albumName: 'Family Vacation',
    source: 'watched',
    status: 'COMPLETED',
    totalCount: 140,
    uploadedCount: 128,
    skippedCount: 12,
    failedCount: 0,
    totalBytes: 536_870_912,
    durationMs: 45_200,
    startedAt: new Date(twoHoursAgoMs - 45_200).toISOString(),
    startedAtMs: twoHoursAgoMs - 45_200,
    finishedAt: new Date(twoHoursAgoMs).toISOString(),
    finishedAtMs: twoHoursAgoMs,
  },
  {
    id: 'Run 0',
    accountEmail: 'lumen.preview@example.com',
    albumName: '',
    source: 'cli',
    status: 'COMPLETED',
    totalCount: 12,
    uploadedCount: 12,
    skippedCount: 0,
    failedCount: 0,
    totalBytes: 38_400_000,
    durationMs: 6_100,
    startedAt: new Date(yesterdayMs - 6_100).toISOString(),
    startedAtMs: yesterdayMs - 6_100,
    finishedAt: new Date(yesterdayMs).toISOString(),
    finishedAtMs: yesterdayMs,
  },
]

export const mockHistoryItemsByRun: Record<string, BackupHistoryItem[]> = {
  'Run 2': [
    {
      id: 101,
      runId: 'Run 2',
      accountEmail: 'clara.oswald@gmail.com',
      filePath: '/home/user/Pictures/Camera Roll 2026/Corrupt_Archive.raw',
      fileName: 'Corrupt_Archive.raw',
      status: 'FAILED',
      mediaKey: '',
      errorMessage: 'Unrecognized codec header or invalid EXIF stream.',
      skipReason: '',
      albumName: 'Camera Roll 2026',
      sizeBytes: 24_600_000,
      durationMs: 410,
      timestamp: new Date(tenMinsAgoMs - 15_000).toISOString(),
      timestampMs: tenMinsAgoMs - 15_000,
    },
    {
      id: 102,
      runId: 'Run 2',
      accountEmail: 'clara.oswald@gmail.com',
      filePath: '/home/user/Pictures/Camera Roll 2026/Video_Exceeds_Quota.mp4',
      fileName: 'Video_Exceeds_Quota.mp4',
      status: 'FAILED',
      mediaKey: '',
      errorMessage: 'Google Photos storage quota exceeded for non-saver mode.',
      skipReason: '',
      albumName: 'Camera Roll 2026',
      sizeBytes: 64_200_000,
      durationMs: 650,
      timestamp: new Date(tenMinsAgoMs - 12_000).toISOString(),
      timestampMs: tenMinsAgoMs - 12_000,
    },
    {
      id: 103,
      runId: 'Run 2',
      accountEmail: 'clara.oswald@gmail.com',
      filePath: '/home/user/Pictures/Camera Roll 2026/Locked_File.png',
      fileName: 'Locked_File.png',
      status: 'FAILED',
      mediaKey: '',
      errorMessage: 'Resource temporarily locked by another local process.',
      skipReason: '',
      albumName: 'Camera Roll 2026',
      sizeBytes: 3_150_000,
      durationMs: 180,
      timestamp: new Date(tenMinsAgoMs - 9_000).toISOString(),
      timestampMs: tenMinsAgoMs - 9_000,
    },
    {
      id: 104,
      runId: 'Run 2',
      accountEmail: 'clara.oswald@gmail.com',
      filePath: '/home/user/Pictures/Camera Roll 2026/DSC_1042.JPG',
      fileName: 'DSC_1042.JPG',
      status: 'UPLOADED',
      mediaKey: 'AF1QipMockMediaKey1042',
      errorMessage: '',
      skipReason: '',
      albumName: 'Camera Roll 2026',
      sizeBytes: 4_200_000,
      durationMs: 320,
      timestamp: new Date(tenMinsAgoMs - 6_000).toISOString(),
      timestampMs: tenMinsAgoMs - 6_000,
    },
    {
      id: 105,
      runId: 'Run 2',
      accountEmail: 'clara.oswald@gmail.com',
      filePath: '/home/user/Pictures/Camera Roll 2026/DSC_1041.JPG',
      fileName: 'DSC_1041.JPG',
      status: 'UPLOADED',
      mediaKey: 'AF1QipMockMediaKey1041',
      errorMessage: '',
      skipReason: '',
      albumName: 'Camera Roll 2026',
      sizeBytes: 3_800_000,
      durationMs: 290,
      timestamp: new Date(tenMinsAgoMs - 5_000).toISOString(),
      timestampMs: tenMinsAgoMs - 5_000,
    },
    {
      id: 106,
      runId: 'Run 2',
      accountEmail: 'clara.oswald@gmail.com',
      filePath: '/home/user/Pictures/Camera Roll 2026/IMG_9910.JPG',
      fileName: 'IMG_9910.JPG',
      status: 'SKIPPED',
      mediaKey: '',
      errorMessage: '',
      skipReason: 'File checksum matches existing item in Google Photos',
      albumName: 'Camera Roll 2026',
      sizeBytes: 2_500_000,
      durationMs: 20,
      timestamp: new Date(tenMinsAgoMs - 4_000).toISOString(),
      timestampMs: tenMinsAgoMs - 4_000,
    },
  ],
  'Run 1': [
    {
      id: 201,
      runId: 'Run 1',
      accountEmail: 'clara.oswald@gmail.com',
      filePath: '/home/user/Pictures/Family Vacation/IMG_5012.HEIC',
      fileName: 'IMG_5012.HEIC',
      status: 'UPLOADED',
      mediaKey: 'AF1QipMockMediaKey5012',
      errorMessage: '',
      skipReason: '',
      albumName: 'Family Vacation',
      sizeBytes: 3_950_000,
      durationMs: 310,
      timestamp: new Date(twoHoursAgoMs - 20_000).toISOString(),
      timestampMs: twoHoursAgoMs - 20_000,
    },
    {
      id: 202,
      runId: 'Run 1',
      accountEmail: 'clara.oswald@gmail.com',
      filePath: '/home/user/Pictures/Family Vacation/VID_5013.MOV',
      fileName: 'VID_5013.MOV',
      status: 'SKIPPED',
      mediaKey: '',
      errorMessage: '',
      skipReason: 'Already in Google Photos (local cache)',
      albumName: 'Family Vacation',
      sizeBytes: 28_400_000,
      durationMs: 12,
      timestamp: new Date(twoHoursAgoMs - 10_000).toISOString(),
      timestampMs: twoHoursAgoMs - 10_000,
    },
  ],
  'Run 0': [
    {
      id: 301,
      runId: 'Run 0',
      accountEmail: 'lumen.preview@example.com',
      filePath: '/home/user/Pictures/CLI/Screenshot_01.png',
      fileName: 'Screenshot_01.png',
      status: 'UPLOADED',
      mediaKey: 'AF1QipMockMediaKey301',
      errorMessage: '',
      skipReason: '',
      albumName: '',
      sizeBytes: 1_850_000,
      durationMs: 210,
      timestamp: new Date(yesterdayMs).toISOString(),
      timestampMs: yesterdayMs,
    },
  ],
}

export function queryMockBackupHistory(opts: BackupHistoryQueryOptions = {}): BackupHistoryResponse {
  const q = (opts.search || '').trim().toLowerCase()
  const status = (opts.statusFilter || 'ALL').trim().toUpperCase()
  const account = (opts.accountEmail || '').trim().toLowerCase()

  const filtered = mockHistoryRuns.filter((run) => {
    if (account && run.accountEmail.toLowerCase() !== account) {
      return false
    }
    const items = mockHistoryItemsByRun[run.id] || []
    if (status && status !== 'ALL') {
      if (status === 'UPLOADED') {
        if (!(run.uploadedCount > 0 || items.some((i) => i.status === 'UPLOADED'))) return false
      } else if (status === 'SKIPPED') {
        if (!(run.skippedCount > 0 || items.some((i) => i.status === 'SKIPPED'))) return false
      } else if (status === 'FAILED') {
        if (!(run.failedCount > 0 || run.status === 'FAILED' || items.some((i) => i.status === 'FAILED'))) return false
      } else if (run.status.toUpperCase() !== status) {
        return false
      }
    }
    if (q) {
      const matchesRun =
        run.id.toLowerCase().includes(q) ||
        run.albumName.toLowerCase().includes(q) ||
        run.accountEmail.toLowerCase().includes(q) ||
        run.source.toLowerCase().includes(q)
      const matchesItem = items.some(
        (i) =>
          i.fileName.toLowerCase().includes(q) ||
          i.filePath.toLowerCase().includes(q) ||
          i.errorMessage.toLowerCase().includes(q) ||
          i.skipReason.toLowerCase().includes(q),
      )
      if (!matchesRun && !matchesItem) return false
    }
    return true
  })

  const totalUploaded = filtered.reduce((acc, r) => acc + r.uploadedCount, 0)
  const totalSkipped = filtered.reduce((acc, r) => acc + r.skippedCount, 0)
  const totalFailed = filtered.reduce((acc, r) => acc + r.failedCount, 0)
  const offset = Math.max(0, opts.offset ?? 0)
  const limit = Math.max(1, opts.limit ?? 50)

  return {
    runs: filtered.slice(offset, offset + limit),
    totalRuns: filtered.length,
    totalUploaded,
    totalSkipped,
    totalFailed,
  }
}

export function queryMockBackupRunItems(
  runId: string,
  opts: BackupRunItemsQueryOptions = {},
): BackupRunItemsResponse {
  const q = (opts.search || '').trim().toLowerCase()
  const status = (opts.statusFilter || 'ALL').trim().toUpperCase()
  const all = mockHistoryItemsByRun[runId] || []

  const filtered = all.filter((item) => {
    if (status && status !== 'ALL' && item.status.toUpperCase() !== status) {
      return false
    }
    if (q) {
      const hit =
        item.fileName.toLowerCase().includes(q) ||
        item.filePath.toLowerCase().includes(q) ||
        item.errorMessage.toLowerCase().includes(q) ||
        item.skipReason.toLowerCase().includes(q)
      if (!hit) return false
    }
    return true
  })

  const offset = Math.max(0, opts.offset ?? 0)
  const limit = Math.max(1, opts.limit ?? 200)
  return {
    items: filtered.slice(offset, offset + limit),
    totalItems: filtered.length,
  }
}

export function deleteMockBackupRun(runId: string): boolean {
  const idx = mockHistoryRuns.findIndex((r) => r.id === runId)
  if (idx === -1) return false
  mockHistoryRuns.splice(idx, 1)
  delete mockHistoryItemsByRun[runId]
  return true
}

export function clearMockBackupHistory(): number {
  const count = mockHistoryRuns.length
  mockHistoryRuns.splice(0, mockHistoryRuns.length)
  for (const key of Object.keys(mockHistoryItemsByRun)) {
    delete mockHistoryItemsByRun[key]
  }
  mockProblems.splice(0, mockProblems.length)
  return count
}

export const mockLogEntries: LogEntry[] = [
  ...mockProblems,
  new LogEntry({
    id: 'log_4',
    timestamp: new Date(Date.now() - 1000 * 60 * 9).toISOString(),
    level: 'INFO',
    category: 'Upload',
    runId: 'Run 2',
    fileName: 'DSC_1042.JPG',
    outcome: 'UPLOADED',
    sizeBytes: 4200000,
    durationMs: 320,
    userMessage: 'Backed up successfully',
  }),
  new LogEntry({
    id: 'log_5',
    timestamp: new Date(Date.now() - 1000 * 60 * 9).toISOString(),
    level: 'INFO',
    category: 'Upload',
    runId: 'Run 2',
    fileName: 'DSC_1041.JPG',
    outcome: 'UPLOADED',
    sizeBytes: 3800000,
    durationMs: 290,
    userMessage: 'Backed up successfully',
  }),
  new LogEntry({
    id: 'log_6',
    timestamp: new Date(Date.now() - 1000 * 60 * 10).toISOString(),
    level: 'INFO',
    category: 'Upload',
    runId: 'Run 2',
    fileName: 'IMG_9910.JPG',
    outcome: 'SKIPPED_CACHE',
    sizeBytes: 2500000,
    userMessage: 'File checksum matches existing item in Google Photos',
  }),
  new LogEntry({
    id: 'log_7',
    timestamp: new Date(Date.now() - 1000 * 60 * 15).toISOString(),
    level: 'INFO',
    category: 'System',
    userMessage: 'Backup worker pool initialized (threads: 4)',
  }),
  new LogEntry({
    id: 'log_8',
    timestamp: new Date(Date.now() - 1000 * 60 * 45).toISOString(),
    level: 'INFO',
    category: 'Upload',
    runId: 'Run 1',
    userMessage: 'Batch Run 1 completed: 128 completed, 12 skipped, 0 failed in 45s',
  }),
]

export const mockState = reactive<MockState>({
  enabled: false,
  currentView: 'drop',
  account: 'clara.oswald@gmail.com',
  accounts: ['clara.oswald@gmail.com', 'lumen.preview@example.com'],
})

const nowSec = Math.floor(Date.now() / 1000)

export const mockTrackedAlbums: TrackedAlbum[] = [
  {
    accountEmail: 'clara.oswald@gmail.com',
    name: 'Family Vacation 2026',
    albumKey: 'AF1QipMockFamilyVacation2026Key9876543210',
    createdAt: nowSec - 86400 * 14,
    lastUsedAt: nowSec - 3600 * 2,
    missingOnRemote: false,
  },
  {
    accountEmail: 'clara.oswald@gmail.com',
    name: 'Old Screenshots',
    albumKey: 'AF1QipMockOldScreenshots404Key1234567890',
    createdAt: nowSec - 86400 * 45,
    lastUsedAt: nowSec - 86400 * 3,
    missingOnRemote: true,
  },
  {
    accountEmail: 'lumen.preview@example.com',
    name: 'Japan Autumn Trip',
    albumKey: 'AF1QipMockJapanAutumn2025Key5566778899',
    createdAt: nowSec - 86400 * 30,
    lastUsedAt: nowSec - 86400,
    missingOnRemote: false,
  },
]

export const mockWatchedFolderConfigs: WatchedFolderConfig[] = [
  new WatchedFolderConfig({
    path: '/home/user/Pictures/Family Vacation',
    accountEmail: 'clara.oswald@gmail.com',
    enabled: true,
    includeSubfolders: true,
    albumMode: 'custom',
    albumNameOrKey: 'AF1QipMockFamilyVacation2026Key9876543210',
    mediaFilter: 'all',
    excludePatterns: ['*.tmp', 'Screenshots/*'],
    includeExtensions: [],
    minFileSizeBytes: null,
    maxFileSizeBytes: null,
    deleteAfterBackup: false,
  }),
  new WatchedFolderConfig({
    path: '/home/user/Pictures/Old Screenshots',
    accountEmail: 'clara.oswald@gmail.com',
    enabled: true,
    includeSubfolders: false,
    albumMode: 'custom',
    albumNameOrKey: 'AF1QipMockOldScreenshots404Key1234567890',
    mediaFilter: 'photos_only',
    excludePatterns: [],
    includeExtensions: [],
    minFileSizeBytes: null,
    maxFileSizeBytes: null,
    deleteAfterBackup: false,
  }),
  new WatchedFolderConfig({
    path: '/home/user/Pictures/Camera Roll',
    accountEmail: 'clara.oswald@gmail.com',
    enabled: true,
    includeSubfolders: false,
    albumMode: 'auto',
    albumNameOrKey: '',
    mediaFilter: 'skip_raw',
    excludePatterns: [],
    includeExtensions: [],
    minFileSizeBytes: null,
    maxFileSizeBytes: null,
    deleteAfterBackup: false,
  }),
]

export const mockHashEntries: HashCacheEntry[] = [
  {
    accountEmail: 'clara.oswald@gmail.com',
    sha1B64: '2jmj7l5rSw0yVb/vlWAYkK/YBwk=',
    mediaKey: 'AF1QipMockMediaKey1042',
    fileSize: 4_250_000,
    mtime: nowSec - 3600 * 5,
    createdAt: nowSec - 3600 * 5,
    filePath: '/home/user/Pictures/Family Vacation/DSC_1042.JPG',
  },
  {
    accountEmail: 'clara.oswald@gmail.com',
    sha1B64: '9xK2mQp8Rv4sLt1wXyZ3aB5cDeF=',
    mediaKey: 'AF1QipMockMediaKey1041',
    fileSize: 3_810_000,
    mtime: nowSec - 3600 * 6,
    createdAt: nowSec - 3600 * 6,
    filePath: '/home/user/Pictures/Family Vacation/DSC_1041.JPG',
  },
  {
    accountEmail: 'clara.oswald@gmail.com',
    sha1B64: '7pN8qRs2Tu5vWx9yZ1aB3cDeFgH=',
    mediaKey: 'AF1QipMockMediaKey5012',
    fileSize: 5_120_000,
    mtime: nowSec - 86400 * 2,
    createdAt: nowSec - 86400 * 2,
    filePath: '/home/user/Pictures/Family Vacation/IMG_5012.HEIC',
  },
  {
    accountEmail: 'clara.oswald@gmail.com',
    sha1B64: '4cD5eF6gH7iJ8kL9mN0oP1qR2sT=',
    mediaKey: 'AF1QipMockMediaKey5013',
    fileSize: 28_400_000,
    mtime: nowSec - 86400 * 3,
    createdAt: nowSec - 86400 * 3,
    filePath: '/home/user/Pictures/Family Vacation/sub/VID_5013.MOV',
  },
  {
    accountEmail: 'clara.oswald@gmail.com',
    sha1B64: '8uV9wX0yZ1aB2cD3eF4gH5iJ6kL=',
    mediaKey: 'AF1QipMockMediaKey9910',
    fileSize: 2_540_000,
    mtime: nowSec - 86400 * 7,
    createdAt: nowSec - 86400 * 7,
    filePath: '/home/user/Pictures/Camera Roll/IMG_9910.JPG',
  },
  {
    accountEmail: 'lumen.preview@example.com',
    sha1B64: '1mN2oP3qR4sT5uV6wX7yZ8aB9cD=',
    mediaKey: 'AF1QipMockMediaKey301',
    fileSize: 1_850_000,
    mtime: nowSec - 86400,
    createdAt: nowSec - 86400,
    filePath: '/home/user/Pictures/CLI/Screenshot_01.png',
  },
]

export function searchMockHashEntries(
  accountEmail: string,
  query: string,
  limit: number,
  offset: number,
): HashCacheSearchResult {
  const acct = (accountEmail || '').trim().toLowerCase()
  const q = (query || '').trim().toLowerCase()
  const filtered = mockHashEntries.filter((entry) => {
    if (acct && entry.accountEmail.toLowerCase() !== acct) return false
    if (!q) return true
    return (
      entry.filePath.toLowerCase().includes(q) ||
      entry.sha1B64.toLowerCase().includes(q) ||
      entry.mediaKey.toLowerCase().includes(q)
    )
  })
  const safeOffset = Math.max(0, offset || 0)
  const safeLimit = Math.max(1, limit || 25)
  return {
    entries: filtered.slice(safeOffset, safeOffset + safeLimit).map((e) => ({ ...e })),
    totalCount: filtered.length,
  }
}

export function deleteMockHashEntries(accountEmail: string, targets: string[]): number {
  const acct = (accountEmail || '').trim().toLowerCase()
  const targetSet = new Set(targets)
  let removed = 0
  for (let i = mockHashEntries.length - 1; i >= 0; i--) {
    const entry = mockHashEntries[i]
    if (acct && entry.accountEmail.toLowerCase() !== acct) continue
    if (targetSet.has(entry.sha1B64) || targetSet.has(entry.filePath)) {
      mockHashEntries.splice(i, 1)
      removed++
    }
  }
  return removed
}

export function clearMockHashEntries(): number {
  const count = mockHashEntries.length
  mockHashEntries.splice(0, mockHashEntries.length)
  return count
}

export function scanMockReclaimableSpace(
  folderPath: string,
  accountEmail: string,
  includeSubfolders: boolean,
): ReclaimableSpaceScan {
  const cleanFolder = (folderPath || '/home/user/Pictures/Family Vacation').replace(/[/\\]+$/, '')
  const acct = (accountEmail || mockState.account || 'clara.oswald@gmail.com').trim()
  const baseFiles: ReclaimableFile[] = [
    {
      path: `${cleanFolder}/DSC_1042.JPG`,
      fileName: 'DSC_1042.JPG',
      sizeBytes: 4_250_000,
      sha1B64: '2jmj7l5rSw0yVb/vlWAYkK/YBwk=',
      mediaKey: 'AF1QipMockMediaKey1042',
    },
    {
      path: `${cleanFolder}/DSC_1041.JPG`,
      fileName: 'DSC_1041.JPG',
      sizeBytes: 3_810_000,
      sha1B64: '9xK2mQp8Rv4sLt1wXyZ3aB5cDeF=',
      mediaKey: 'AF1QipMockMediaKey1041',
    },
    {
      path: `${cleanFolder}/IMG_5012.HEIC`,
      fileName: 'IMG_5012.HEIC',
      sizeBytes: 5_120_000,
      sha1B64: '7pN8qRs2Tu5vWx9yZ1aB3cDeFgH=',
      mediaKey: 'AF1QipMockMediaKey5012',
    },
  ]
  if (includeSubfolders) {
    baseFiles.push({
      path: `${cleanFolder}/sub/VID_5013.MOV`,
      fileName: 'VID_5013.MOV',
      sizeBytes: 28_400_000,
      sha1B64: '4cD5eF6gH7iJ8kL9mN0oP1qR2sT=',
      mediaKey: 'AF1QipMockMediaKey5013',
    })
  }
  const totalBytes = baseFiles.reduce((acc, f) => acc + f.sizeBytes, 0)
  return {
    folderPath: cleanFolder,
    accountEmail: acct,
    files: baseFiles,
    totalBytes,
    skippedUnverified: 2,
  }
}

export function freeUpMockSpace(
  paths: string[],
  accountEmail: string,
  folderPath?: string,
): FreeUpSpaceResult {
  const scan = scanMockReclaimableSpace(folderPath || '/home/user/Pictures/Family Vacation', accountEmail, true)
  const sizeByPath = new Map(scan.files.map((f) => [f.path, f.sizeBytes]))
  let freedBytes = 0
  for (const p of paths) {
    freedBytes += sizeByPath.get(p) ?? 3_500_000
  }
  return {
    trashedCount: paths.length,
    freedBytes,
    skippedCount: 0,
    errors: [],
  }
}

export function runMockDiagnostics(): DiagnosticsReport {
  return {
    appVersion: '2.2.0-dev',
    os: 'linux',
    arch: 'x86_64',
    generatedAt: new Date().toISOString(),
    passedCount: 4,
    warningCount: 1,
    failedCount: 0,
    checks: [
      {
        id: 'api_connectivity',
        name: 'Google Photos API',
        description: 'Verifies HTTPS reachability to Google Photos upload and RPC endpoints.',
        status: 'passed',
        details: 'HTTPS 200 OK (TLS 1.3)',
        durationMs: 38,
      },
      {
        id: 'account_credentials',
        name: 'Account Credentials',
        description: 'Checks OS keyring token availability and active session binding.',
        status: 'passed',
        details: '2 configured accounts verified in OS keyring',
        durationMs: 12,
      },
      {
        id: 'hash_cache_db',
        name: 'Local Hash Cache',
        description: 'Verifies SQLite cache integrity and read/write permissions.',
        status: 'passed',
        details: `SQLite WAL healthy (${mockHashEntries.length} entries indexed)`,
        durationMs: 6,
      },
      {
        id: 'disk_space',
        name: 'Local Storage Space',
        description: 'Checks available disk space on config and cache partition.',
        status: 'warning',
        details: '4.2 GiB free (recommended >= 5.0 GiB for large video staging)',
        durationMs: 4,
      },
      {
        id: 'system_tray',
        name: 'Desktop Tray Service',
        description: 'Checks StatusNotifierItem / AppIndicator support in current session.',
        status: 'not_applicable',
        details: 'Mock preview mode (headless web check)',
        durationMs: 0,
      },
    ],
  }
}

export function formatMockDiagnosticsReport(report: DiagnosticsReport): string {
  const lines = [
    `Lumen Diagnostics Report (Redacted)`,
    `Version: ${report.appVersion}`,
    `Platform: ${report.os}/${report.arch}`,
    `Generated: ${report.generatedAt}`,
    `Summary: ${report.passedCount} passed, ${report.warningCount} warning, ${report.failedCount} failed`,
    '',
    ...report.checks.map(
      (c) =>
        `[${c.status.toUpperCase()}] ${c.name}${c.durationMs > 0 ? ` (${c.durationMs} ms)` : ''}\n  ${c.details}`,
    ),
  ]
  return lines.join('\n')
}

// Timer for simulated upload
let mockProgressInterval: ReturnType<typeof setInterval> | null = null

export const isDebugBinary = ref(false)

export async function detectDebugBuild(): Promise<boolean> {
  try {
    const isDebug = await ConfigManager.IsDebugBuild()
    isDebugBinary.value = !!isDebug
    return !!isDebug
  } catch {
    return false
  }
}

export function isDevMode(): boolean {
  return import.meta.env.DEV || isDebugBinary.value
}

export function initMockMode(): boolean {
  if (!isDevMode()) return false

  const params = new URLSearchParams(window.location.search)
  const isMockParam = params.get('mock') === '1'
  const isStoredMock = localStorage.getItem('lumen_mock_active') === 'true'

  if (isMockParam || isStoredMock) {
    mockState.enabled = true
    localStorage.setItem('lumen_mock_active', 'true')
    return true
  }

  return false
}

export function setMockView(view: MockState['currentView']) {
  if (!isDevMode()) return
  mockState.currentView = view

  if (mockProgressInterval) {
    clearInterval(mockProgressInterval)
    mockProgressInterval = null
  }

  if (view === 'uploading') {
    uploadManager.state.scanProgress.isScanning = false
    uploadManager.resetUploadResults()
    simulateUploadProgress()
  } else if (view === 'results') {
    uploadManager.state.scanProgress.isScanning = false
    simulateResults()
  } else if (view === 'indexing') {
    uploadManager.state.isUploading = false
    uploadManager.state.scanProgress = {
      isScanning: true,
      currentDirectory: '/home/user/Pictures/Summer 2026',
      filesFound: 342,
    }
  } else {
    uploadManager.state.isUploading = false
    uploadManager.state.scanProgress.isScanning = false
    uploadManager.resetUploadResults()
  }
}

export function toggleMockMode(): boolean {
  if (!isDevMode()) return false
  mockState.enabled = !mockState.enabled
  localStorage.setItem('lumen_mock_active', mockState.enabled ? 'true' : 'false')

  if (!mockState.enabled) {
    if (mockProgressInterval) {
      clearInterval(mockProgressInterval)
      mockProgressInterval = null
    }
    uploadManager.state.isUploading = false
    uploadManager.resetUploadResults()
  } else {
    setMockView('drop')
  }

  return mockState.enabled
}

function simulateUploadProgress() {
  const state = uploadManager.state
  state.isUploading = true
  state.totalFiles = 48
  state.uploadedFiles = 12
  state.totalBytes = 256 * 1024 * 1024
  state.uploadedBytes = 64 * 1024 * 1024
  state.startTime = Date.now() - 15000
  state.uploadSpeed = 18.4 * 1024 * 1024

  // Sample threads
  state.threads.clear()
  state.threads.set(1, {
    WorkerID: 1,
    Status: 'uploading',
    FilePath: '/Photos/2026/DSC_0891.JPG',
    FileName: 'DSC_0891.JPG',
    Message: formatThreadMessage('Backing up full resolution...'),
    BytesUploaded: 14 * 1024 * 1024,
    BytesTotal: 22 * 1024 * 1024,
    Attempt: 1,
  })
  state.threads.set(2, {
    WorkerID: 2,
    Status: 'uploading',
    FilePath: '/Photos/2026/IMG_4412.MOV',
    FileName: 'IMG_4412.MOV',
    Message: formatThreadMessage('Streaming video track...'),
    BytesUploaded: 42 * 1024 * 1024,
    BytesTotal: 65 * 1024 * 1024,
    Attempt: 1,
  })
  state.threads.set(3, {
    WorkerID: 3,
    Status: 'checking',
    FilePath: '/Photos/2026/PANO_002.HEIC',
    FileName: 'PANO_002.HEIC',
    Message: formatThreadMessage('Checking cloud duplicate fingerprint...'),
    BytesUploaded: 0,
    BytesTotal: 8 * 1024 * 1024,
    Attempt: 1,
  })
  state.threads.set(4, {
    WorkerID: 4,
    Status: 'completed',
    FilePath: '/Photos/2026/IMG_4411.JPG',
    FileName: 'IMG_4411.JPG',
    Message: formatThreadMessage('Backed up successfully'),
    BytesUploaded: 12 * 1024 * 1024,
    BytesTotal: 12 * 1024 * 1024,
    Attempt: 1,
  })

  mockProgressInterval = setInterval(() => {
    if (state.uploadedFiles < state.totalFiles) {
      state.uploadedFiles += 1
      const remainingFiles = state.totalFiles - state.uploadedFiles
      if (remainingFiles <= 0) {
        state.uploadedBytes = state.totalBytes
      } else {
        const remainingBytes = state.totalBytes - state.uploadedBytes
        const bytesToAdd = Math.max(1024 * 1024, Math.round(remainingBytes / (remainingFiles + 1)))
        state.uploadedBytes = Math.min(state.totalBytes, state.uploadedBytes + bytesToAdd)
      }
      state.uploadSpeed = (16 + Math.random() * 6) * 1024 * 1024
    } else {
      setMockView('results')
    }
  }, 1200)
}

function simulateResults() {
  const state = uploadManager.state
  state.isUploading = false
  state.totalFiles = 48
  state.uploadedFiles = 48

  state.results.success = Array.from({ length: 42 }, (_, i) => ({
    path: `/Photos/2026/DSC_${1000 + i}.JPG`,
    mediaKey: `AF1Qip_${i}mockKey`,
  }))

  state.results.fail = [
    {
      path: '/Photos/2026/Corrupt_Archive.raw',
      error: formatErrorMessage('Unrecognized codec header or invalid EXIF stream'),
    },
    {
      path: '/Photos/2026/Video_Exceeds_Quota.mp4',
      error: formatErrorMessage('Google Photos quota exceeded for non-saver mode'),
    },
    {
      path: '/Photos/2026/Locked_File.png',
      error: formatErrorMessage('Resource temporarily unavailable (os error 11)'),
    },
  ]

  state.results.skipped = [
    {
      paths: ['/Photos/2026/IMG_9910.JPG'],
      code: 'already-present',
      reason: formatSkipReason('File checksum matches existing item in Google Photos', 'already-present'),
    },
    {
      paths: ['/Photos/2026/IMG_9911.JPG'],
      code: 'already-present',
      reason: formatSkipReason('File checksum matches existing item in Google Photos', 'already-present'),
    },
    {
      paths: ['/Photos/2026/Unsupported.xyz'],
      code: 'unsupported-extension',
      reason: formatSkipReason('File extension .xyz is filtered by unsupported files filter', 'unsupported-extension'),
    },
  ]

  state.results.warnings = [
    {
      paths: ['/Photos/2026/LivePhoto_MissingMOV.HEIC'],
      code: 'incomplete-live-photo',
      reason: formatSkipReason('Live photo image found without matching MOV component', 'incomplete-live-photo'),
    },
  ]
}

export function triggerMockCircuitBreaker(reason: 'SIGN_IN_REQUIRED' | 'ACCOUNT_RESTRICTED' | 'RATE_LIMITED') {
  if (!isDevMode()) return
  uploadManager.state.isUploading = false
  if (reason === 'RATE_LIMITED') {
    uploadManager.state.accountBlocked = {
      isBlocked: true,
      reason: 'RATE_LIMITED',
      email: mockState.account,
      message: 'Google asked Lumen to slow down (HTTP 429)',
      resumeAt: Date.now() + 30 * 1000,
    }
  } else if (reason === 'ACCOUNT_RESTRICTED') {
    uploadManager.state.accountBlocked = {
      isBlocked: true,
      reason: 'ACCOUNT_RESTRICTED',
      email: mockState.account,
      message: 'Google has restricted this account (AccountDisabled)',
    }
  } else {
    uploadManager.state.accountBlocked = {
      isBlocked: true,
      reason: 'SIGN_IN_REQUIRED',
      email: mockState.account,
      message: 'Google is asking you to sign in again (HTTP 401)',
    }
  }
}

export function clearMockCircuitBreaker() {
  uploadManager.clearAccountBlocked()
}
