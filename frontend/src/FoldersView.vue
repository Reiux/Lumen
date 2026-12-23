<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { toast } from 'vue-sonner'
import { Events } from '@wailsio/runtime'
import { ConfigManager } from '../bindings/app/core'
import { WatchedFolderConfig } from '../bindings/app/core/models'
import type { AlbumSyncProgress, TrackedAlbum } from './types/albums'
import type { FreeUpSpaceResult } from './types/cache'
import BacklogConfirmModal from './components/BacklogConfirmModal.vue'
import FreeUpSpaceModal from './components/FreeUpSpaceModal.vue'
import M3Button from './components/ui/M3Button.vue'
import M3ButtonGroup from './components/ui/M3ButtonGroup.vue'
import M3Chip from './components/ui/M3Chip.vue'
import M3Fab from './components/ui/M3Fab.vue'
import M3Icon from './components/ui/M3Icon.vue'
import M3IconButton from './components/ui/M3IconButton.vue'
import M3LoadingIndicator from './components/ui/M3LoadingIndicator.vue'
import M3Select from './components/ui/M3Select.vue'
import M3Shape from './components/ui/M3Shape.vue'
import M3Switch from './components/ui/M3Switch.vue'
import M3TextField from './components/ui/M3TextField.vue'
import M3WavyProgress from './components/ui/M3WavyProgress.vue'
import { useDialogFocusTrap } from './utils/useDialogFocusTrap'

const { t } = useI18n()

const emit = defineEmits<{
  (e: 'uploadFolder', path: string): void
  (e: 'openAlbums'): void
}>()

const isLoading = ref(true)
const watchFoldersEnabled = ref(false)
const globalPairLivePhotos = ref(false)
const watchedConfigs = ref<WatchedFolderConfig[]>([])
const trackedAlbums = ref<TrackedAlbum[]>([])
const accountsList = ref<string[]>([])
const selectedAccount = ref('')
const inotifyError = ref('')
const isAddingFolder = ref(false)
const recentAlbums = ref<string[]>([])
const albumNicknamesByAccount = ref<Record<string, Record<string, string | undefined>>>({})
const nicknameDrafts = ref<Record<string, string>>({})
const excludePatternDrafts = ref<Record<string, string>>({})
const excludePatternErrors = ref<Record<string, string>>({})
const includeExtensionDrafts = ref<Record<string, string>>({})
const includeExtensionErrors = ref<Record<string, string>>({})
const minSizeMbDrafts = ref<Record<string, string>>({})
const maxSizeMbDrafts = ref<Record<string, string>>({})
const sizeBoundsErrors = ref<Record<string, string>>({})

// Free Up Space Modal state
const showFreeUpSpaceModal = ref(false)
const freeUpSpaceTarget = ref<{
  folderPath: string
  accountEmail: string
  includeSubfolders: boolean
} | null>(null)

const mediaFilterOptions = computed(() => [
  { value: 'all', label: t('folders.mediaFilterAll') },
  { value: 'photos_only', label: t('folders.mediaFilterPhotos') },
  { value: 'videos_only', label: t('folders.mediaFilterVideos') },
  { value: 'skip_raw', label: t('folders.mediaFilterSkipRaw') },
])

// Inline Sync Existing state
const syncingFolderPath = ref<string | null>(null)
const syncProgress = ref<AlbumSyncProgress | null>(null)
const isCancellingSync = ref(false)

const accountSelectOptions = computed(() => [
  {
    value: '',
    label: t('folders.defaultAccount', { account: selectedAccount.value || t('about.active') }),
  },
  ...accountsList.value.map((acc) => ({
    value: acc,
    label: acc,
  })),
])

// Pending backlog dialog state
const pendingBacklog = ref<{ folder: string; count: number; account: string } | null>(null)
const isConfirmingBacklog = ref(false)

// Broad folder confirmation state
const pendingBroadFolder = ref<WatchedFolderConfig | null>(null)
const showBroadWarning = ref(false)
const broadWarningDialogCardRef = ref<HTMLElement | null>(null)

useDialogFocusTrap(() => showBroadWarning.value, broadWarningDialogCardRef, {
  onEscape: cancelBroadFolder,
})

// Expand/collapse per folder card
const expandedFolders = ref<Record<string, boolean>>({})

function toggleExpand(path: string) {
  expandedFolders.value[path] = !expandedFolders.value[path]
}

function folderBasename(path: string): string {
  if (!path) return ''
  const trimmed = path.replace(/[/\\]+$/, '')
  const parts = trimmed.split(/[/\\]/)
  return parts[parts.length - 1] || path
}

function isBroadDirectory(path: string): boolean {
  const p = path.replace(/[/\\]+$/, '')
  return (
    p === '' ||
    p === '/' ||
    p === '/home' ||
    p === '/root' ||
    p === '/Users' ||
    /^[a-zA-Z]:$/.test(p)
  )
}

function resolveFolderAccount(cfg?: WatchedFolderConfig): string {
  return cfg?.accountEmail || selectedAccount.value || ''
}

function getAlbumNickname(keyOrName: string, accountEmail?: string): string {
  const cleanKey = keyOrName.trim()
  if (!cleanKey) return ''
  const acc = accountEmail || selectedAccount.value || ''
  return albumNicknamesByAccount.value[acc]?.[cleanKey] || ''
}

function getAlbumLabel(keyOrName: string, accountEmail?: string): string {
  if (!keyOrName) return ''
  return getAlbumNickname(keyOrName, accountEmail) || keyOrName
}

function syncNicknameDraft(cfg: WatchedFolderConfig) {
  nicknameDrafts.value[cfg.path] = getAlbumNickname(cfg.albumNameOrKey || '', resolveFolderAccount(cfg))
}

function bytesToMbString(bytes?: number | null): string {
  if (bytes === undefined || bytes === null || !Number.isFinite(bytes)) return ''
  const mb = bytes / (1024 * 1024)
  return String(Number(mb.toFixed(2)))
}

function syncFolderRuleDrafts(cfg: WatchedFolderConfig) {
  excludePatternDrafts.value[cfg.path] = (cfg.excludePatterns || []).join(', ')
  excludePatternErrors.value[cfg.path] = ''
  includeExtensionDrafts.value[cfg.path] = (cfg.includeExtensions || []).join(', ')
  includeExtensionErrors.value[cfg.path] = ''
  minSizeMbDrafts.value[cfg.path] = bytesToMbString(cfg.minFileSizeBytes)
  maxSizeMbDrafts.value[cfg.path] = bytesToMbString(cfg.maxFileSizeBytes)
  sizeBoundsErrors.value[cfg.path] = ''
}

const LIVE_PHOTO_STILL_EXTENSIONS = new Set(['heic', 'heif', 'jpg', 'jpeg'])
const INCLUDE_EXTENSION_RE = /^[a-z0-9]{1,16}$/

function parseIncludeExtensionsDraft(raw: string): {
  extensions: string[]
  errorKey: '' | 'folders.includeExtensionsInvalid' | 'folders.includeExtensionsMaxCount'
} {
  const seen = new Set<string>()
  const normalized: string[] = []
  for (const part of raw.split(',')) {
    const trimmed = part.trim()
    if (!trimmed) continue
    const cleaned = trimmed.replace(/^\./, '').toLowerCase()
    if (!INCLUDE_EXTENSION_RE.test(cleaned)) {
      return { extensions: [], errorKey: 'folders.includeExtensionsInvalid' }
    }
    if (!seen.has(cleaned)) {
      seen.add(cleaned)
      normalized.push(cleaned)
    }
  }
  if (normalized.length > 32) {
    return { extensions: [], errorKey: 'folders.includeExtensionsMaxCount' }
  }
  return { extensions: normalized, errorKey: '' }
}

function hasLivePhotoExtensionMismatch(cfg: WatchedFolderConfig): boolean {
  if (!globalPairLivePhotos.value) return false
  const raw = includeExtensionDrafts.value[cfg.path]
  const parsed =
    raw !== undefined
      ? parseIncludeExtensionsDraft(raw)
      : { extensions: cfg.includeExtensions || [], errorKey: '' as const }
  if (parsed.errorKey || parsed.extensions.length === 0) return false
  const hasPhoto = parsed.extensions.some((ext) => LIVE_PHOTO_STILL_EXTENSIONS.has(ext))
  const hasMov = parsed.extensions.includes('mov')
  return (hasPhoto && !hasMov) || (hasMov && !hasPhoto)
}

async function commitIncludeExtensions(cfg: WatchedFolderConfig) {
  const raw = includeExtensionDrafts.value[cfg.path] ?? ''
  const parsed = parseIncludeExtensionsDraft(raw)
  if (parsed.errorKey) {
    includeExtensionErrors.value[cfg.path] = t(parsed.errorKey)
    return
  }
  includeExtensionErrors.value[cfg.path] = ''
  const saved = await updateFolderField(cfg, { includeExtensions: parsed.extensions })
  if (saved) {
    includeExtensionDrafts.value[cfg.path] = parsed.extensions.join(', ')
  }
}

function mediaFilterLabel(filter?: string): string {
  switch (filter) {
    case 'photos_only':
      return t('folders.mediaFilterPhotos')
    case 'videos_only':
      return t('folders.mediaFilterVideos')
    case 'skip_raw':
      return t('folders.mediaFilterSkipRaw')
    default:
      return t('folders.mediaFilterAll')
  }
}

async function onMediaFilterChipUpdate(
  cfg: WatchedFolderConfig,
  value: string,
  selected: boolean,
) {
  if (selected) {
    await updateFolderField(cfg, { mediaFilter: value as WatchedFolderConfig['mediaFilter'] })
  } else if (value !== 'all') {
    await updateFolderField(cfg, { mediaFilter: 'all' })
  }
}

async function commitExcludePatterns(cfg: WatchedFolderConfig) {
  const raw = excludePatternDrafts.value[cfg.path] ?? ''
  const patterns = raw
    .split(',')
    .map((p) => p.trim())
    .filter((p) => p.length > 0)
  if (patterns.length > 32) {
    excludePatternErrors.value[cfg.path] = t('folders.excludePatternsMaxCount')
    return
  }
  if (patterns.some((p) => p.length > 256 || p.includes('\0'))) {
    excludePatternErrors.value[cfg.path] = t('folders.excludePatternsMaxLen')
    return
  }
  excludePatternErrors.value[cfg.path] = ''
  await updateFolderField(cfg, { excludePatterns: patterns })
}

async function commitSizeBounds(cfg: WatchedFolderConfig) {
  const parseMb = (raw: string): { ok: true; bytes: number | null } | { ok: false } => {
    const trimmed = (raw ?? '').trim()
    if (!trimmed) return { ok: true, bytes: null }
    const num = Number(trimmed)
    if (!Number.isFinite(num) || num < 0) return { ok: false }
    return { ok: true, bytes: Math.round(num * 1024 * 1024) }
  }
  const minRes = parseMb(minSizeMbDrafts.value[cfg.path] ?? '')
  const maxRes = parseMb(maxSizeMbDrafts.value[cfg.path] ?? '')
  if (!minRes.ok || !maxRes.ok) {
    sizeBoundsErrors.value[cfg.path] = t('folders.sizeInvalidError')
    return
  }
  if (minRes.bytes !== null && maxRes.bytes !== null && minRes.bytes > maxRes.bytes) {
    sizeBoundsErrors.value[cfg.path] = t('folders.sizeMinExceedsMax')
    return
  }
  sizeBoundsErrors.value[cfg.path] = ''
  await updateFolderField(cfg, {
    minFileSizeBytes: minRes.bytes,
    maxFileSizeBytes: maxRes.bytes,
  })
}

async function onToggleDeleteAfterBackup(cfg: WatchedFolderConfig, enabled: boolean) {
  await updateFolderField(cfg, { deleteAfterBackup: enabled })
}

function openFreeUpSpace(cfg: WatchedFolderConfig) {
  const acct = resolveFolderAccount(cfg)
  if (!acct) {
    toast.info(t('accounts.signInPrompt'))
    return
  }
  freeUpSpaceTarget.value = {
    folderPath: cfg.path,
    accountEmail: acct,
    includeSubfolders: cfg.includeSubfolders,
  }
  showFreeUpSpaceModal.value = true
}

function handleFreeUpSpaceCompleted(_result: FreeUpSpaceResult) {
  void loadData()
}

function resolveTargetAlbum(cfg: WatchedFolderConfig): string {
  if (cfg.albumMode === 'auto') {
    return folderBasename(cfg.path)
  }
  if (cfg.albumMode === 'custom') {
    return (cfg.albumNameOrKey || '').trim()
  }
  return ''
}

function hasAlbumTarget(cfg: WatchedFolderConfig): boolean {
  return cfg.albumMode === 'auto' || (cfg.albumMode === 'custom' && Boolean(cfg.albumNameOrKey?.trim()))
}

function extractAlbumKey(raw: string): string {
  const idx = raw.indexOf('AF1Qip')
  if (idx === -1) return raw.trim()
  return raw.slice(idx).split(/[?#/&\s]/)[0]
}

function findTrackedAlbumForFolder(cfg: WatchedFolderConfig): TrackedAlbum | undefined {
  const target = resolveTargetAlbum(cfg)
  if (!target) return undefined
  const acct = resolveFolderAccount(cfg).toLowerCase()
  const keyCandidate = extractAlbumKey(target)
  return trackedAlbums.value.find((a) => {
    if (acct && a.accountEmail.toLowerCase() !== acct) return false
    return (
      a.albumKey === keyCandidate ||
      a.albumKey === target ||
      a.name.toLowerCase() === target.toLowerCase()
    )
  })
}

function isFolderAlbumMissing(cfg: WatchedFolderConfig): boolean {
  return Boolean(findTrackedAlbumForFolder(cfg)?.missingOnRemote)
}

function inlineSyncPercent(): number {
  if (!syncProgress.value) return 0
  if (syncProgress.value.phase === 'complete') return 100
  const total = syncProgress.value.matchedCached || syncProgress.value.totalFiles
  if (total <= 0) return 0
  return Math.min(100, Math.round((syncProgress.value.attachedCount / total) * 100))
}

async function refreshTrackedAlbums() {
  try {
    trackedAlbums.value = (await ConfigManager.GetTrackedAlbums()) || []
  } catch (err) {
    console.debug('Failed to refresh tracked albums:', err)
  }
}

async function syncExistingForFolder(cfg: WatchedFolderConfig) {
  const targetAlbum = resolveTargetAlbum(cfg)
  if (!targetAlbum || syncingFolderPath.value) return

  syncingFolderPath.value = cfg.path
  isCancellingSync.value = false
  syncProgress.value = {
    folderPath: cfg.path,
    albumName: getAlbumLabel(targetAlbum, resolveFolderAccount(cfg)),
    phase: 'scanning',
    scannedFiles: 0,
    totalFiles: 0,
    matchedCached: 0,
    attachedCount: 0,
    currentFile: '',
  }

  try {
    const res = await ConfigManager.SyncFolderToAlbum(
      cfg.path,
      targetAlbum,
      resolveFolderAccount(cfg) || undefined,
      cfg.includeSubfolders,
    )
    if (res.cancelled) {
      toast.info(t('albums.toastSyncCancelled'))
    } else if (res.missingOnRemote) {
      toast.error(t('albums.toastSyncMissing404', { album: res.albumName || targetAlbum }))
    } else if (res.attachedCount > 0) {
      toast.success(
        t('albums.toastSyncSuccess', {
          attached: res.attachedCount,
          album: res.albumName || targetAlbum,
        }),
      )
    } else {
      toast.info(t('albums.toastSyncNoCached', { scanned: res.totalScanned }))
    }
    await refreshTrackedAlbums()
  } catch (err) {
    toast.error(t('albums.toastActionFailed'), {
      description: err instanceof Error ? err.message : String(err),
    })
  } finally {
    syncingFolderPath.value = null
    isCancellingSync.value = false
    syncProgress.value = null
  }
}

async function cancelFolderSync() {
  isCancellingSync.value = true
  try {
    await ConfigManager.CancelAlbumSync()
  } catch (err) {
    console.error('Failed to cancel album sync:', err)
  }
}

async function loadData() {
  try {
    isLoading.value = true
    const settings = await ConfigManager.GetSettings()
    watchFoldersEnabled.value = !!settings?.watchFoldersEnabled
    globalPairLivePhotos.value = !!settings?.pairLivePhotos

    const accounts = await ConfigManager.GetAccounts()
    selectedAccount.value = accounts?.selected || ''
    const accList = (accounts?.accounts || []).map((a) => a.email)
    if (selectedAccount.value && !accList.includes(selectedAccount.value)) {
      accList.push(selectedAccount.value)
    }
    accountsList.value = accList

    watchedConfigs.value = (await ConfigManager.GetWatchedFolderConfigs()) || []
    trackedAlbums.value = (await ConfigManager.GetTrackedAlbums()) || []
    inotifyError.value = (await ConfigManager.GetInotifyError()) || ''

    const accountsToFetch = new Set<string>()
    if (selectedAccount.value) accountsToFetch.add(selectedAccount.value)
    for (const fc of watchedConfigs.value) {
      if (fc.accountEmail) accountsToFetch.add(fc.accountEmail)
    }
    const nextNicknames: Record<string, Record<string, string | undefined>> = {}
    await Promise.all(
      Array.from(accountsToFetch).map(async (acc) => {
        nextNicknames[acc] = (await ConfigManager.GetAlbumNicknames(acc)) || {}
      }),
    )
    albumNicknamesByAccount.value = nextNicknames
    recentAlbums.value = (await ConfigManager.GetRecentAlbums()) || []

    // Default expand all enabled folders and sync nickname & rule drafts
    for (const fc of watchedConfigs.value) {
      if (expandedFolders.value[fc.path] === undefined) {
        expandedFolders.value[fc.path] = fc.enabled
      }
      syncNicknameDraft(fc)
      syncFolderRuleDrafts(fc)
    }
  } catch (err) {
    console.error('Failed to load folders config:', err)
  } finally {
    isLoading.value = false
  }
}

async function onToggleMasterSwitch(enabled: boolean) {
  const prev = watchFoldersEnabled.value
  watchFoldersEnabled.value = enabled
  try {
    await ConfigManager.SetWatchFoldersEnabled(enabled)
    toast.success(enabled ? t('folders.toastWatcherActive') : t('folders.toastWatcherDisabled'))
  } catch (err) {
    watchFoldersEnabled.value = prev
    console.error('Failed to toggle folder watcher:', err)
    toast.error(t('folders.toastWatcherError'))
  }
}

async function addFolder() {
  try {
    isAddingFolder.value = true
    const selected = await ConfigManager.PickWatchedFolder()
    if (!selected || !selected.trim()) return
    const folder = selected.trim()

    // Check if already added
    const alreadyExists = watchedConfigs.value.some((c) => c.path === folder)
    if (alreadyExists) {
      toast.info(t('folders.toastFolderExists'))
      return
    }

    const activeAccount = selectedAccount.value || ''
    const backlog = await ConfigManager.CountFolderBacklog(folder)
    if (backlog > 0) {
      pendingBacklog.value = {
        folder,
        count: backlog,
        account: activeAccount,
      }
    } else {
      await ConfigManager.AddWatchedFolderWithAccount(folder, activeAccount)
      await loadData()
      toast.success(t('folders.toastFolderAdded', { name: folderBasename(folder) }))
    }
  } catch (err) {
    console.error('Failed to add watched folder:', err)
    toast.error(t('folders.toastFolderAddError'))
  } finally {
    isAddingFolder.value = false
  }
}

async function confirmBacklog(uploadBacklog: boolean) {
  if (!pendingBacklog.value || isConfirmingBacklog.value) return
  const { folder, account } = pendingBacklog.value
  isConfirmingBacklog.value = true
  try {
    await ConfigManager.AddWatchedFolderWithAccount(folder, account)
    await loadData()
    if (uploadBacklog) {
      await ConfigManager.StartWatchedFolderUpload(folder)
      toast.success(t('folders.toastFolderBackupStarted', { name: folderBasename(folder) }))
    } else {
      toast.success(t('folders.toastFolderWatched', { name: folderBasename(folder) }))
    }
  } catch (err) {
    console.error('Failed to add watched folder with backlog:', err)
    toast.error(t('folders.toastFolderWatchError'))
  } finally {
    isConfirmingBacklog.value = false
    pendingBacklog.value = null
  }
}

function cancelBacklog() {
  if (isConfirmingBacklog.value) return
  pendingBacklog.value = null
}

async function toggleFolderEnabled(cfg: WatchedFolderConfig) {
  const prevSnapshot = { ...cfg }
  cfg.enabled = !cfg.enabled
  if (cfg.enabled) {
    expandedFolders.value[cfg.path] = true
  }
  await saveFolderConfig(cfg, prevSnapshot)
}

async function toggleIncludeSubfolders(cfg: WatchedFolderConfig) {
  if (!cfg.includeSubfolders && isBroadDirectory(cfg.path)) {
    pendingBroadFolder.value = cfg
    showBroadWarning.value = true
    return
  }
  const prevSnapshot = { ...cfg }
  cfg.includeSubfolders = !cfg.includeSubfolders
  await saveFolderConfig(cfg, prevSnapshot)
}

async function confirmBroadFolder() {
  const folder = pendingBroadFolder.value
  pendingBroadFolder.value = null
  showBroadWarning.value = false
  if (folder) {
    const prevSnapshot = { ...folder }
    folder.includeSubfolders = true
    await saveFolderConfig(folder, prevSnapshot)
  }
}

function cancelBroadFolder() {
  pendingBroadFolder.value = null
  showBroadWarning.value = false
}

async function updateFolderField(cfg: WatchedFolderConfig, patch: Partial<WatchedFolderConfig>): Promise<boolean> {
  const prevSnapshot = { ...cfg }
  Object.assign(cfg, patch)
  syncNicknameDraft(cfg)
  return await saveFolderConfig(cfg, prevSnapshot)
}

async function saveFolderConfig(cfg: WatchedFolderConfig, prevSnapshot?: WatchedFolderConfig): Promise<boolean> {
  try {
    await ConfigManager.UpdateWatchedFolderConfig(cfg)
    syncNicknameDraft(cfg)
    inotifyError.value = (await ConfigManager.GetInotifyError()) || ''
    return true
  } catch (err) {
    if (prevSnapshot) {
      Object.assign(cfg, prevSnapshot)
      syncNicknameDraft(cfg)
    } else {
      await loadData()
    }
    console.error('Failed to update folder configuration:', err)
    toast.error(t('folders.toastSettingsError'))
    return false
  }
}

async function removeFolder(cfg: WatchedFolderConfig) {
  try {
    await ConfigManager.RemoveWatchedFolder(cfg.path)
    watchedConfigs.value = watchedConfigs.value.filter((c) => c.path !== cfg.path)
    delete expandedFolders.value[cfg.path]
    delete nicknameDrafts.value[cfg.path]
    delete excludePatternDrafts.value[cfg.path]
    delete excludePatternErrors.value[cfg.path]
    delete includeExtensionDrafts.value[cfg.path]
    delete includeExtensionErrors.value[cfg.path]
    delete minSizeMbDrafts.value[cfg.path]
    delete maxSizeMbDrafts.value[cfg.path]
    delete sizeBoundsErrors.value[cfg.path]
    inotifyError.value = (await ConfigManager.GetInotifyError()) || ''
    toast.success(t('folders.toastFolderRemoved', { name: folderBasename(cfg.path) }))
  } catch (err) {
    console.error('Failed to remove watched folder:', err)
    toast.error(t('folders.toastFolderRemoveError'))
  }
}

async function onUploadNow(cfg: WatchedFolderConfig) {
  try {
    await ConfigManager.StartWatchedFolderUpload(cfg.path)
    toast.success(t('folders.toastBackupQueued', { name: folderBasename(cfg.path) }))
  } catch (err) {
    console.error('Failed to start watched folder backup:', err)
    toast.error(t('backup.toastStartFailed'), {
      description: err instanceof Error ? err.message : String(err),
    })
  }
}

async function saveAlbumNickname(accountEmail: string, key: string, nickname: string, folderPath?: string) {
  const targetAccount = accountEmail || selectedAccount.value
  if (!targetAccount || !key.trim()) return
  try {
    await ConfigManager.SetAlbumNickname(targetAccount, key.trim(), nickname.trim())
    albumNicknamesByAccount.value = {
      ...albumNicknamesByAccount.value,
      [targetAccount]: (await ConfigManager.GetAlbumNicknames(targetAccount)) || {},
    }
    if (folderPath) {
      nicknameDrafts.value[folderPath] = getAlbumNickname(key, targetAccount)
    }
    toast.success(t('folders.toastNicknameSaved'))
  } catch (err) {
    console.error('Failed to save album nickname:', err)
    toast.error(t('folders.toastSettingsError'))
  }
}

let unlistenTrayWatcher: (() => void) | null = null
let unlistenAlbumSync: (() => void) | null = null

onMounted(() => {
  loadData()
  unlistenTrayWatcher = Events.On('tray:watcher-changed', (event: { data: boolean }) => {
    watchFoldersEnabled.value = Boolean(event?.data)
  })
  unlistenAlbumSync = Events.On('album-sync:progress', (event: { data: AlbumSyncProgress }) => {
    if (event?.data && syncingFolderPath.value === event.data.folderPath) {
      syncProgress.value = event.data
    }
  })
})

onUnmounted(() => {
  if (unlistenTrayWatcher) {
    unlistenTrayWatcher()
    unlistenTrayWatcher = null
  }
  if (unlistenAlbumSync) {
    unlistenAlbumSync()
    unlistenAlbumSync = null
  }
})
</script>

<template>
  <div class="flex flex-col gap-6 max-w-4xl mx-auto px-4 pt-6 pb-12 w-full min-h-full">
    <!-- Header banner -->
    <div class="flex flex-col sm:flex-row items-start sm:items-center justify-between gap-4">
      <div class="flex items-center gap-4 min-w-0">
        <M3Shape
          name="8-leaf-clover"
          hover-name="sunny"
          :size="48"
          tone="primary"
        >
          <M3Icon
            name="folder_special"
            :size="24"
            :filled="true"
          />
        </M3Shape>
        <div class="min-w-0">
          <h1 class="m3-headline-large text-[var(--md-sys-color-on-surface)] leading-tight">
            {{ t('folders.title') }}
          </h1>
          <p class="m3-body-medium mt-0.5">
            {{ t('folders.subtitle') }}
          </p>
        </div>
      </div>

      <div class="flex flex-wrap items-center gap-3 shrink-0">
        <span
          v-if="watchFoldersEnabled"
          class="inline-flex items-center gap-1.5 rounded-full bg-[var(--md-sys-color-tertiary-container)] px-3 py-1.5 m3-label-medium text-[var(--md-sys-color-on-tertiary-container)] shrink-0"
        >
          <M3Icon
            name="visibility"
            :size="16"
            :filled="true"
          />
          <span>{{ t('about.active') }}</span>
        </span>

        <M3Fab
          variant="extended"
          color="primary-container"
          icon="create_new_folder"
          :label="isAddingFolder ? t('folders.selecting') : t('folders.addFolder')"
          :aria-label="isAddingFolder ? t('folders.selecting') : t('folders.addFolder')"
          :disabled="isAddingFolder"
          class="shrink-0"
          @click="addFolder"
        />
      </div>
    </div>

    <!-- Master Watcher Switch Card -->
    <div class="rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container)] p-4 sm:p-5 transition-colors duration-[var(--md-sys-motion-duration-effects)] ease-[var(--md-sys-motion-easing-effects)]">
      <div class="flex items-center justify-between gap-4">
        <div class="flex flex-col pr-2">
          <label
            for="master-watch-folders-switch"
            class="m3-title-medium text-[var(--md-sys-color-on-surface)] cursor-pointer"
          >
            {{ t('folders.autoWatch') }}
          </label>
          <span class="m3-body-medium mt-0.5 leading-relaxed">
            {{ t('folders.autoWatchSubtitle') }}
          </span>
        </div>
        <M3Switch
          id="master-watch-folders-switch"
          :model-value="watchFoldersEnabled"
          :aria-label="t('folders.autoWatchToggleAria')"
          @update:model-value="onToggleMasterSwitch"
        />
      </div>

      <!-- Inotify Limit Warning (Linux) -->
      <div
        v-if="inotifyError"
        class="mt-4 flex items-start gap-2.5 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-error-container)] p-3.5 m3-body-medium text-[var(--md-sys-color-on-error-container)]"
      >
        <M3Icon
          name="error"
          :size="18"
          class="shrink-0 mt-0.5 text-[var(--md-sys-color-on-error-container)]"
        />
        <div class="flex flex-col gap-1 leading-relaxed">
          <span class="m3-title-medium text-[var(--md-sys-color-on-error-container)]">{{ t('folders.watcherWarning') }}</span>
          <span>{{ inotifyError }}</span>
        </div>
      </div>
    </div>

    <!-- Folders List Section -->
    <div class="flex flex-col gap-3">
      <div class="flex items-center justify-between px-1">
        <span class="m3-label-small text-[var(--md-sys-color-on-surface-variant)]">
          {{ t('folders.watchedDirs', { count: watchedConfigs.length }) }}
        </span>
      </div>

      <!-- Loading State -->
      <div
        v-if="isLoading"
        class="flex flex-col items-center justify-center gap-3 rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container-low)] p-12"
      >
        <M3LoadingIndicator size="md" />
      </div>

      <!-- Empty State -->
      <div
        v-else-if="watchedConfigs.length === 0"
        class="flex flex-col items-center justify-center gap-3 rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container-low)] p-12 text-center"
      >
        <M3Shape
          name="clam-shell"
          hover-name="puffy"
          :size="64"
          tone="secondary"
        >
          <M3Icon
            name="folder_off"
            :size="28"
          />
        </M3Shape>
        <div class="flex flex-col gap-1 max-w-sm">
          <h3 class="m3-title-medium text-[var(--md-sys-color-on-surface)]">
            {{ t('folders.noFolders') }}
          </h3>
          <p class="m3-body-medium leading-relaxed">
            {{ t('folders.noFoldersSubtitle') }}
          </p>
        </div>
        <M3Button
          variant="tonal"
          size="s"
          icon="create_new_folder"
          class="mt-2"
          :disabled="isAddingFolder"
          @click="addFolder"
        >
          {{ t('folders.chooseFolder') }}
        </M3Button>
      </div>

      <!-- Folders Cards -->
      <div
        v-else
        class="flex flex-col gap-1"
      >
        <div
          v-for="cfg in watchedConfigs"
          :key="cfg.path"
          class="m3-folder-card rounded-[var(--md-sys-shape-corner-extra-small)] first:rounded-t-[var(--md-sys-shape-corner-large-increased)] last:rounded-b-[var(--md-sys-shape-corner-large-increased)] overflow-hidden"
          :class="cfg.enabled ? 'bg-[var(--md-sys-color-surface-container)]' : 'bg-[var(--md-sys-color-surface-container-low)]'"
        >
          <!-- Main Folder Header Row -->
          <div class="flex items-center justify-between gap-3 p-4 sm:p-5">
            <button
              type="button"
              class="flex items-center gap-3.5 flex-1 min-w-0 min-h-12 p-1.5 -m-1.5 text-left cursor-pointer rounded-[var(--md-sys-shape-corner-medium)]"
              :aria-expanded="!!expandedFolders[cfg.path]"
              @click="toggleExpand(cfg.path)"
            >
              <div
                class="m3-folder-icon flex size-10 shrink-0 items-center justify-center rounded-[var(--md-sys-shape-corner-small)]"
                :class="
                  cfg.enabled
                    ? 'bg-[var(--md-sys-color-primary-container)] text-[var(--md-sys-color-on-primary-container)]'
                    : 'bg-[var(--md-sys-color-surface-container-high)] text-[var(--md-sys-color-on-surface-variant)]'
                "
              >
                <M3Icon
                  name="folder"
                  :filled="cfg.enabled"
                  :size="22"
                />
              </div>

              <div class="flex flex-col min-w-0 flex-1">
                <div class="flex items-center gap-2 flex-wrap">
                  <span class="m3-title-medium text-[var(--md-sys-color-on-surface)] truncate">
                    {{ folderBasename(cfg.path) }}
                  </span>

                  <!-- Subfolders Pill Badge -->
                  <span
                    v-if="cfg.includeSubfolders && cfg.enabled"
                    class="rounded-full bg-[var(--md-sys-color-secondary-container)] px-2.5 py-0.5 m3-label-small text-[var(--md-sys-color-on-secondary-container)]"
                  >
                    {{ t('folders.subfolders') }}
                  </span>

                  <!-- Album Mode Badge (tertiary-container role) -->
                  <span
                    v-if="cfg.albumMode === 'auto' && cfg.enabled"
                    class="rounded-full bg-[var(--md-sys-color-tertiary-container)] px-2.5 py-0.5 m3-label-small text-[var(--md-sys-color-on-tertiary-container)]"
                  >
                    {{ t('folders.autoAlbum') }}
                  </span>
                  <span
                    v-else-if="cfg.albumMode === 'custom' && cfg.albumNameOrKey && cfg.enabled"
                    class="rounded-full bg-[var(--md-sys-color-tertiary-container)] px-2.5 py-0.5 m3-label-small text-[var(--md-sys-color-on-tertiary-container)] truncate max-w-[140px]"
                    :title="cfg.albumNameOrKey"
                  >
                    {{ getAlbumLabel(cfg.albumNameOrKey, resolveFolderAccount(cfg)) }}
                  </span>

                  <!-- Missing Album 404 Badge -->
                  <span
                    v-if="isFolderAlbumMissing(cfg)"
                    class="rounded-full bg-[var(--md-sys-color-error-container)] px-2.5 py-0.5 m3-label-small text-[var(--md-sys-color-on-error-container)]"
                  >
                    {{ t('folders.missingAlbumBadge') }}
                  </span>
                </div>

                <span
                  class="m3-mono m3-body-medium truncate mt-0.5"
                  :title="cfg.path"
                >
                  {{ cfg.path }}
                </span>
              </div>
            </button>

            <!-- Header Controls -->
            <div class="flex items-center gap-1 shrink-0">
              <M3IconButton
                icon="backup"
                variant="standard"
                size="s"
                :title="t('folders.backupFolderAria')"
                :aria-label="t('folders.backupFolderAria')"
                @click="onUploadNow(cfg)"
              />

              <M3Switch
                :model-value="cfg.enabled"
                :aria-label="t('folders.toggleWatchAria', { name: folderBasename(cfg.path) })"
                @update:model-value="toggleFolderEnabled(cfg)"
              />

              <M3IconButton
                icon="delete"
                variant="standard"
                size="s"
                destructive
                :title="t('folders.removeFolderAria')"
                :aria-label="t('folders.removeFolderAria')"
                @click="removeFolder(cfg)"
              />

              <M3IconButton
                icon="expand_more"
                variant="standard"
                size="s"
                :aria-label="t('folders.toggleOptionsAria')"
                :aria-expanded="!!expandedFolders[cfg.path]"
                class="transition-transform duration-[var(--md-sys-motion-duration-spatial)] ease-[var(--md-sys-motion-easing-spatial)]"
                :class="expandedFolders[cfg.path] ? 'rotate-180' : ''"
                @click="toggleExpand(cfg.path)"
              />
            </div>
          </div>

          <!-- Folder Card Action Bar -->
          <div class="flex flex-wrap items-center justify-between gap-2 px-4 pb-4 sm:px-5">
            <div class="flex flex-wrap items-center gap-1.5 min-w-0">
              <span
                v-if="cfg.mediaFilter && cfg.mediaFilter !== 'all'"
                class="rounded-full bg-[var(--md-sys-color-tertiary-container)] px-2.5 py-0.5 m3-label-small text-[var(--md-sys-color-on-tertiary-container)]"
              >
                {{ mediaFilterLabel(cfg.mediaFilter) }}
              </span>
              <span
                v-if="cfg.deleteAfterBackup"
                class="rounded-full bg-[var(--md-sys-color-warning-container)] px-2.5 py-0.5 m3-label-small text-[var(--md-sys-color-on-warning-container)]"
              >
                {{ t('folders.deleteAfterBackupBadge') }}
              </span>
            </div>

            <M3ButtonGroup class="ml-auto flex-wrap">
              <M3Button
                variant="tonal"
                size="s"
                icon="delete_sweep"
                data-testid="folder-free-up-space-btn"
                @click="openFreeUpSpace(cfg)"
              >
                <span>{{ t('folders.freeUpSpace') }}</span>
              </M3Button>
            </M3ButtonGroup>
          </div>

          <!-- Inline Missing Album 404 Banner -->
          <div
            v-if="isFolderAlbumMissing(cfg)"
            class="mx-4 mb-3 sm:mx-5 flex flex-wrap items-center justify-between gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-error-container)] px-3.5 py-2.5 text-[var(--md-sys-color-on-error-container)]"
          >
            <div class="flex items-center gap-2 min-w-0 flex-1">
              <M3Icon
                name="link_off"
                :size="18"
                class="shrink-0 text-[var(--md-sys-color-on-error-container)]"
              />
              <span class="m3-body-small text-[var(--md-sys-color-on-error-container)]">
                {{ t('folders.missingAlbumBanner') }}
              </span>
            </div>
            <M3Button
              variant="filled"
              destructive
              size="xs"
              icon="photo_library"
              @click="emit('openAlbums')"
            >
              {{ t('folders.fixInAlbums') }}
            </M3Button>
          </div>

          <!-- Inline Album Sync Progress Bar -->
          <div
            v-if="syncingFolderPath === cfg.path && syncProgress"
            class="mx-4 mb-3 sm:mx-5 flex flex-col gap-2 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container-high)] p-3.5"
          >
            <div class="flex items-center justify-between gap-2">
              <span class="m3-body-small text-[var(--md-sys-color-on-surface)] truncate">
                {{
                  t('folders.syncingInline', {
                    album: syncProgress.albumName,
                    scanned: syncProgress.scannedFiles,
                    total: syncProgress.totalFiles,
                    attached: syncProgress.attachedCount,
                  })
                }}
              </span>
              <M3Button
                variant="text"
                size="xs"
                :disabled="isCancellingSync"
                @click="cancelFolderSync"
              >
                {{ t('folders.cancelSync') }}
              </M3Button>
            </div>
            <M3WavyProgress
              :value="inlineSyncPercent()"
              :max="100"
              :indeterminate="syncProgress.phase === 'scanning' || syncProgress.phase === 'hashing'"
            />
          </div>

          <!-- Expanded Folder Settings Section (spatial spring for grid-rows, effects spring for opacity) -->
          <div
            class="m3-folder-expand grid"
            :class="expandedFolders[cfg.path] ? 'grid-rows-[1fr] opacity-100' : 'grid-rows-[0fr] opacity-0 pointer-events-none'"
          >
            <div class="overflow-hidden">
              <div class="flex flex-col gap-1 bg-[var(--md-sys-color-surface-container-high)] p-4">
                <!-- 1. Include Subfolders Option -->
                <div class="flex items-center justify-between gap-4 rounded-[var(--md-sys-shape-corner-extra-small)] first:rounded-t-[var(--md-sys-shape-corner-small)] last:rounded-b-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-surface-container-lowest)] p-3.5">
                  <div class="flex flex-col pr-2">
                    <span class="m3-title-medium text-[var(--md-sys-color-on-surface)]">
                      {{ t('folders.includeSubfolders') }}
                    </span>
                    <span class="m3-body-medium mt-0.5">
                      {{ t('folders.subfoldersDesc') }}
                    </span>
                  </div>
                  <M3Switch
                    :model-value="cfg.includeSubfolders"
                    :aria-label="t('folders.includeSubfoldersAria', { name: folderBasename(cfg.path) })"
                    @update:model-value="toggleIncludeSubfolders(cfg)"
                  />
                </div>

                <!-- 2. Target Album Option -->
                <div class="flex flex-col gap-3 rounded-[var(--md-sys-shape-corner-extra-small)] first:rounded-t-[var(--md-sys-shape-corner-small)] last:rounded-b-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-surface-container-lowest)] p-3.5">
                  <div class="flex flex-col">
                    <span class="m3-title-medium text-[var(--md-sys-color-on-surface)]">
                      {{ t('folders.destAlbum') }}
                    </span>
                    <span class="m3-body-medium mt-0.5">
                      {{ t('folders.destAlbumDesc') }}
                    </span>
                  </div>

                  <!-- Connected Mode Button Group -->
                  <M3ButtonGroup
                    :connected="true"
                    class="flex-wrap w-fit"
                  >
                    <M3Button
                      size="xs"
                      :toggle="true"
                      :selected="cfg.albumMode === 'none' || !cfg.albumMode"
                      :variant="cfg.albumMode === 'none' || !cfg.albumMode ? 'tonal' : 'text'"
                      @click="updateFolderField(cfg, { albumMode: 'none' })"
                    >
                      {{ t('folders.modeNone') }}
                    </M3Button>
                    <M3Button
                      size="xs"
                      :toggle="true"
                      :selected="cfg.albumMode === 'auto'"
                      :variant="cfg.albumMode === 'auto' ? 'tonal' : 'text'"
                      @click="updateFolderField(cfg, { albumMode: 'auto' })"
                    >
                      {{ t('folders.modeAuto') }}
                    </M3Button>
                    <M3Button
                      size="xs"
                      :toggle="true"
                      :selected="cfg.albumMode === 'custom'"
                      :variant="cfg.albumMode === 'custom' ? 'tonal' : 'text'"
                      @click="updateFolderField(cfg, { albumMode: 'custom' })"
                    >
                      {{ t('folders.modeCustom') }}
                    </M3Button>
                  </M3ButtonGroup>

                  <!-- Album Input when Specific Album is Selected -->
                  <div
                    v-if="cfg.albumMode === 'custom'"
                    class="flex flex-col gap-3 pt-2"
                  >
                    <M3TextField
                      :id="`album-input-${cfg.path}`"
                      v-model="cfg.albumNameOrKey"
                      :label="t('folders.albumInputLabel')"
                      label-bg="var(--md-sys-color-surface-container-lowest)"
                      style="--m3-field-bg: var(--md-sys-color-surface-container-lowest)"
                      :placeholder="t('folders.albumInputPlaceholder')"
                      variant="outlined"
                      leading-icon="folder"
                      @change="saveFolderConfig(cfg)"
                    />

                    <!-- Editable Nickname if using an AF1Qip album key -->
                    <div
                      v-if="cfg.albumNameOrKey && cfg.albumNameOrKey.trim().startsWith('AF1Qip')"
                      class="flex flex-col gap-2 rounded-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-surface-container)] p-4"
                    >
                      <div class="flex flex-col gap-0.5">
                        <span class="m3-title-medium text-[var(--md-sys-color-on-surface)]">
                          {{ t('dialogs.album.nickname') }}
                        </span>
                        <span class="m3-body-medium leading-relaxed">
                          {{ t('folders.albumNicknameDesc') }}
                        </span>
                      </div>
                      <div class="pt-2">
                        <M3TextField
                          :id="`album-nickname-${cfg.path}`"
                          v-model="nicknameDrafts[cfg.path]"
                          :label="t('dialogs.album.nicknameLabel')"
                          label-bg="var(--md-sys-color-surface-container)"
                          style="--m3-field-bg: var(--md-sys-color-surface-container)"
                          :placeholder="t('dialogs.album.nicknamePlaceholder')"
                          variant="outlined"
                          leading-icon="label"
                          @change="(val: string) => saveAlbumNickname(resolveFolderAccount(cfg), cfg.albumNameOrKey, val, cfg.path)"
                        />
                      </div>
                    </div>

                    <!-- Recent Albums Filter Chips -->
                    <div
                      v-if="recentAlbums.length > 0"
                      class="flex flex-col gap-1.5 pt-1"
                    >
                      <span class="m3-label-small text-[var(--md-sys-color-on-surface-variant)]">
                        {{ t('dialogs.album.recentAlbums') }}
                      </span>
                      <div
                        role="group"
                        :aria-label="t('dialogs.album.recentAlbums')"
                        class="flex flex-wrap gap-1.5 max-h-28 overflow-y-auto"
                      >
                        <M3Chip
                          v-for="recent in recentAlbums"
                          :key="recent"
                          variant="filter"
                          :selected="cfg.albumNameOrKey === recent"
                          icon="folder"
                          :aria-label="getAlbumLabel(recent, resolveFolderAccount(cfg))"
                          @update:selected="updateFolderField(cfg, { albumNameOrKey: recent })"
                        >
                          <span class="max-w-[130px] truncate">{{ getAlbumLabel(recent, resolveFolderAccount(cfg)) }}</span>
                        </M3Chip>
                      </div>
                    </div>
                  </div>

                  <!-- Sync existing to album button -->
                  <div
                    v-if="hasAlbumTarget(cfg)"
                    class="flex flex-wrap items-center justify-between gap-2 pt-1"
                  >
                    <M3Button
                      variant="tonal"
                      size="s"
                      icon="sync"
                      :disabled="Boolean(syncingFolderPath)"
                      :loading="syncingFolderPath === cfg.path"
                      @click="syncExistingForFolder(cfg)"
                    >
                      {{ t('folders.syncExistingToAlbum') }}
                    </M3Button>
                  </div>
                </div>

                <!-- 3. Target Account Selector (if multiple accounts exist) -->
                <div
                  v-if="accountsList.length > 1"
                  class="flex items-center justify-between gap-4 rounded-[var(--md-sys-shape-corner-extra-small)] first:rounded-t-[var(--md-sys-shape-corner-small)] last:rounded-b-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-surface-container-lowest)] p-3.5"
                >
                  <div class="flex flex-col pr-2">
                    <span class="m3-title-medium text-[var(--md-sys-color-on-surface)]">
                      {{ t('folders.account') }}
                    </span>
                    <span class="m3-body-medium mt-0.5">
                      {{ t('folders.accountDesc') }}
                    </span>
                  </div>
                  <M3Select
                    :model-value="cfg.accountEmail || ''"
                    :options="accountSelectOptions"
                    :aria-label="t('folders.account')"
                    @update:model-value="(val) => { cfg.accountEmail = String(val); saveFolderConfig(cfg) }"
                  />
                </div>

                <!-- 4. Per-Folder Backup Rules -->
                <div
                  data-testid="folder-backup-rules"
                  class="flex flex-col gap-3 rounded-[var(--md-sys-shape-corner-extra-small)] first:rounded-t-[var(--md-sys-shape-corner-small)] last:rounded-b-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-surface-container-low)] p-4"
                >
                  <div class="flex items-center gap-2.5">
                    <M3Icon
                      name="tune"
                      :size="20"
                      class="text-[var(--md-sys-color-primary)] shrink-0"
                    />
                    <div class="flex flex-col min-w-0">
                      <span class="m3-title-medium text-[var(--md-sys-color-on-surface)]">
                        {{ t('folders.backupRules') }}
                      </span>
                      <span class="m3-body-small text-[var(--md-sys-color-on-surface-variant)]">
                        {{ t('folders.backupRulesDesc') }}
                      </span>
                    </div>
                  </div>

                  <!-- Media Filter Chips -->
                  <div class="flex flex-col gap-2.5 rounded-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-surface-container)] px-3.5 py-3">
                    <div class="flex flex-col min-w-0">
                      <span class="m3-title-medium text-[var(--md-sys-color-on-surface)]">
                        {{ t('folders.mediaFilter') }}
                      </span>
                      <span class="m3-body-small text-[var(--md-sys-color-on-surface-variant)]">
                        {{ t('folders.mediaFilterDesc') }}
                      </span>
                    </div>
                    <div
                      role="group"
                      :aria-label="t('folders.mediaFilter')"
                      class="flex flex-wrap gap-1.5"
                    >
                      <M3Chip
                        v-for="opt in mediaFilterOptions"
                        :key="opt.value"
                        variant="filter"
                        :selected="(cfg.mediaFilter || 'all') === opt.value"
                        :aria-label="opt.label"
                        @update:selected="(sel) => onMediaFilterChipUpdate(cfg, opt.value, sel)"
                      >
                        {{ opt.label }}
                      </M3Chip>
                    </div>
                  </div>

                  <!-- Exclude Patterns -->
                  <div class="flex flex-col gap-2 rounded-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-surface-container)] p-3.5">
                    <M3TextField
                      :id="`exclude-patterns-${cfg.path}`"
                      v-model="excludePatternDrafts[cfg.path]"
                      :label="t('folders.excludePatternsLabel')"
                      label-bg="var(--md-sys-color-surface-container)"
                      style="--m3-field-bg: var(--md-sys-color-surface-container)"
                      :placeholder="t('folders.excludePatternsPlaceholder')"
                      :supporting-text="t('folders.excludePatternsHint')"
                      :error="!!excludePatternErrors[cfg.path]"
                      :error-text="excludePatternErrors[cfg.path]"
                      variant="outlined"
                      leading-icon="filter_alt_off"
                      @change="commitExcludePatterns(cfg)"
                    />
                  </div>

                  <!-- Include Extensions Whitelist -->
                  <div class="flex flex-col gap-2 rounded-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-surface-container)] p-3.5">
                    <M3TextField
                      :id="`include-extensions-${cfg.path}`"
                      v-model="includeExtensionDrafts[cfg.path]"
                      :label="t('folders.includeExtensionsLabel')"
                      label-bg="var(--md-sys-color-surface-container)"
                      style="--m3-field-bg: var(--md-sys-color-surface-container)"
                      :placeholder="t('folders.includeExtensionsPlaceholder')"
                      :supporting-text="t('folders.includeExtensionsHint')"
                      :error="!!includeExtensionErrors[cfg.path]"
                      :error-text="includeExtensionErrors[cfg.path]"
                      variant="outlined"
                      leading-icon="filter_alt"
                      @change="commitIncludeExtensions(cfg)"
                    />
                    <div
                      v-if="hasLivePhotoExtensionMismatch(cfg)"
                      data-testid="live-photo-ext-warning"
                      role="status"
                      class="flex items-start gap-2.5 rounded-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-warning-container)] text-[var(--md-sys-color-on-warning-container)] px-3 py-2.5"
                    >
                      <M3Icon
                        name="warning"
                        :filled="true"
                        :size="18"
                        class="shrink-0 mt-0.5"
                      />
                      <p class="m3-body-small !text-[var(--md-sys-color-on-warning-container)] leading-relaxed">
                        {{ t('folders.includeExtensionsLivePhotoWarning') }}
                      </p>
                    </div>
                  </div>

                  <!-- File Size Bounds (Min MB / Max MB) -->
                  <div class="flex flex-col gap-2 rounded-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-surface-container)] p-3.5">
                    <span class="m3-title-medium text-[var(--md-sys-color-on-surface)]">
                      {{ t('folders.fileSizeBounds') }}
                    </span>
                    <div class="grid grid-cols-1 sm:grid-cols-2 gap-3">
                      <M3TextField
                        :id="`min-size-${cfg.path}`"
                        v-model="minSizeMbDrafts[cfg.path]"
                        type="number"
                        :label="t('folders.minFileSizeMb')"
                        label-bg="var(--md-sys-color-surface-container)"
                        style="--m3-field-bg: var(--md-sys-color-surface-container)"
                        placeholder="0"
                        variant="outlined"
                        leading-icon="compress"
                        :error="!!sizeBoundsErrors[cfg.path]"
                        @change="commitSizeBounds(cfg)"
                      />
                      <M3TextField
                        :id="`max-size-${cfg.path}`"
                        v-model="maxSizeMbDrafts[cfg.path]"
                        type="number"
                        :label="t('folders.maxFileSizeMb')"
                        label-bg="var(--md-sys-color-surface-container)"
                        style="--m3-field-bg: var(--md-sys-color-surface-container)"
                        placeholder="∞"
                        variant="outlined"
                        leading-icon="expand"
                        :error="!!sizeBoundsErrors[cfg.path]"
                        @change="commitSizeBounds(cfg)"
                      />
                    </div>
                    <p
                      v-if="sizeBoundsErrors[cfg.path]"
                      class="m3-body-small text-[var(--md-sys-color-error)] px-1"
                    >
                      {{ sizeBoundsErrors[cfg.path] }}
                    </p>
                    <p
                      v-else
                      class="m3-body-small text-[var(--md-sys-color-on-surface-variant)] px-1"
                    >
                      {{ t('folders.fileSizeBoundsHint') }}
                    </p>
                  </div>

                  <!-- Delete After Backup -->
                  <div class="flex flex-col gap-2.5 rounded-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-surface-container)] p-3.5">
                    <div class="flex items-center justify-between gap-4">
                      <div class="flex flex-col min-w-0 flex-1 pr-2">
                        <label
                          :for="`delete-after-backup-${cfg.path}`"
                          class="m3-title-medium text-[var(--md-sys-color-on-surface)] cursor-pointer"
                        >
                          {{ t('folders.deleteAfterBackup') }}
                        </label>
                        <span class="m3-body-small text-[var(--md-sys-color-on-surface-variant)] mt-0.5">
                          {{ t('folders.deleteAfterBackupDesc') }}
                        </span>
                      </div>
                      <M3Switch
                        :id="`delete-after-backup-${cfg.path}`"
                        :model-value="!!cfg.deleteAfterBackup"
                        variant="danger"
                        :aria-label="t('folders.deleteAfterBackup')"
                        @update:model-value="(val) => onToggleDeleteAfterBackup(cfg, val)"
                      />
                    </div>

                    <div class="flex items-start gap-2.5 rounded-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-warning-container)] text-[var(--md-sys-color-on-warning-container)] px-3 py-2.5">
                      <M3Icon
                        name="recycling"
                        :filled="true"
                        :size="18"
                        class="shrink-0 mt-0.5"
                      />
                      <p class="m3-body-small !text-[var(--md-sys-color-on-warning-container)] leading-relaxed">
                        {{ t('folders.deleteAfterBackupNote') }}
                      </p>
                    </div>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>

    <!-- Free Up Space Modal -->
    <FreeUpSpaceModal
      v-if="freeUpSpaceTarget"
      v-model="showFreeUpSpaceModal"
      :folder-path="freeUpSpaceTarget.folderPath"
      :account-email="freeUpSpaceTarget.accountEmail"
      :include-subfolders="freeUpSpaceTarget.includeSubfolders"
      @completed="handleFreeUpSpaceCompleted"
    />

    <!-- Backlog Confirmation Modal -->
    <BacklogConfirmModal
      :pending-backlog="pendingBacklog"
      :loading="isConfirmingBacklog"
      @cancel="cancelBacklog"
      @confirm="confirmBacklog"
    />

    <!-- Broad Folder Confirmation Modal (M3E Alert Dialog) -->
    <Teleport to="body">
      <Transition name="m3-dialog-modal">
        <div
          v-if="showBroadWarning"
          class="m3-dialog-wrapper fixed inset-0 z-50 grid place-items-center p-4 max-sm:p-0 select-none overflow-y-auto"
          @click.self="cancelBroadFolder"
        >
          <div
            ref="broadWarningDialogCardRef"
            tabindex="-1"
            class="m3-dialog-card m3-dialog-capped m3-dialog-fullscreen-compact max-sm:h-[100dvh] max-sm:max-h-[100dvh] max-sm:max-w-none max-sm:rounded-none relative flex flex-col gap-5 w-full max-w-[440px] rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container-high)] p-6 outline-none overflow-hidden focus-visible:outline-[3px] focus-visible:outline-[var(--md-sys-color-primary)]"
            role="alertdialog"
            aria-modal="true"
            aria-labelledby="broad-warning-title"
            aria-describedby="broad-warning-desc"
          >
            <div class="flex flex-col gap-5 flex-1 min-h-0 overflow-y-auto justify-center sm:justify-start">
              <!-- M3E Centered Hero Icon + Headline -->
              <div class="flex flex-col items-center text-center gap-3">
                <M3Shape
                  name="soft-boom"
                  :size="56"
                  tone="error"
                >
                  <M3Icon
                    name="warning"
                    :filled="true"
                    :size="28"
                  />
                </M3Shape>
                <div class="flex flex-col gap-1.5">
                  <h3
                    id="broad-warning-title"
                    class="m3-headline-small text-[var(--md-sys-color-on-surface)]"
                  >
                    {{ t('folders.broadWarningTitle') }}
                  </h3>
                  <p
                    id="broad-warning-desc"
                    class="m3-body-medium leading-relaxed text-[var(--md-sys-color-on-surface-variant)]"
                  >
                    {{ t('folders.broadWarningP1', { path: pendingBroadFolder?.path }) }}
                  </p>
                </div>
              </div>

              <!-- Tonal Warning Callout -->
              <div class="flex items-start gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] px-4 py-3.5 text-[var(--md-sys-color-on-surface)]">
                <M3Icon
                  name="folder_special"
                  :filled="true"
                  :size="20"
                  class="shrink-0 mt-0.5 text-[var(--md-sys-color-error)]"
                />
                <p class="m3-body-medium leading-snug text-[var(--md-sys-color-on-surface-variant)]">
                  {{ t('folders.broadWarningP2') }}
                </p>
              </div>
            </div>

            <!-- M3E Action Row -->
            <div class="flex items-center justify-end pt-1 shrink-0">
              <M3ButtonGroup class="flex-wrap justify-end">
                <M3Button
                  variant="text"
                  size="s"
                  @click="cancelBroadFolder"
                >
                  {{ t('settings.cancel') }}
                </M3Button>
                <M3Button
                  variant="filled"
                  size="s"
                  @click="confirmBroadFolder"
                >
                  {{ t('folders.enableSubfolders') }}
                </M3Button>
              </M3ButtonGroup>
            </div>
          </div>
        </div>
      </Transition>
    </Teleport>
  </div>
</template>

<style scoped>
.m3-folder-card {
  transition: background-color var(--md-sys-motion-effects);
}

.m3-folder-icon {
  transition:
    background-color var(--md-sys-motion-effects-fast),
    color var(--md-sys-motion-effects-fast);
}

.m3-folder-expand {
  transition:
    grid-template-rows var(--md-sys-motion-spatial),
    opacity var(--md-sys-motion-effects-fast);
}
</style>
