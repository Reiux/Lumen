<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { useColorMode, useWindowSize } from '@vueuse/core'
import { useI18n } from 'vue-i18n'
import { setLocale } from './i18n'
import { formatErrorMessage } from './utils/statusTranslation'
import { toast } from 'vue-sonner'
import { Events } from '@wailsio/runtime'
import { ConfigManager } from '../bindings/app/core'
import type { LogEntry, UpdateInfo } from '../bindings/app/core/models'
import UpdateAvailableModal from './components/UpdateAvailableModal.vue'
import UploadReviewModal, { type ReviewSummary } from './components/UploadReviewModal.vue'
import { tauriInvoke } from './tauri-compat/wails-runtime'
import M3Button from './components/ui/M3Button.vue'
import M3ButtonGroup from './components/ui/M3ButtonGroup.vue'
import M3TextField from './components/ui/M3TextField.vue'
import M3LoadingIndicator from './components/ui/M3LoadingIndicator.vue'
import M3WavyProgress from './components/ui/M3WavyProgress.vue'
import { TooltipProvider } from '@/components/ui/tooltip'
import GoogleAuthSetup from './components/GoogleAuthSetup.vue'
import SettingsPanel from './SettingsPanel.vue'
import FoldersView from './FoldersView.vue'
import AboutView from './AboutView.vue'
import Upload from './Upload.vue'
import UploadResultsCard from './components/UploadResultsCard.vue'
import CircuitBreakerAlert from './components/CircuitBreakerAlert.vue'
import DeveloperView from './DeveloperView.vue'
import EditDisplayNameModal from './components/EditDisplayNameModal.vue'
import RemoveAccountModal from './components/RemoveAccountModal.vue'
import Toaster from './components/ui/sonner/Sonner.vue'
import AppLaunchSplash from './components/AppLaunchSplash.vue'
import LumenLogo from './components/LumenLogo.vue'
import AccountPickerMenu from './components/AccountPickerMenu.vue'
import M3Icon from './components/ui/M3Icon.vue'
import { launchReplayTrigger } from './utils/launchState'
import { uploadManager } from './utils/UploadManager'
import { detectDebugBuild, devOptionsState, isDevMode, mockBatches, mockLogEntries, mockProblems, mockState, setMockView } from './utils/mockMode'
import { preferencesState, refreshLastUpdateCheck, refreshPreferences } from './utils/configStore'
import { useDialogFocusTrap } from './utils/useDialogFocusTrap'
import { cycleNextTheme, themePulseCounter } from './utils/theme'
import {
  displayNameFromEmail,
  getAvatarColor,
  getCustomAvatar,
  getEmailInitial,
  processImageFile,
  saveCustomAvatar,
} from './utils/avatar'
import './index.css'

useColorMode().value = 'dark'

const { t } = useI18n()

const { state: uploadState } = uploadManager
const copyButtonText = ref('Copy as JSON')
const isAppReady = ref(false)
const isSaverMode = ref(false)

function handleResetToEmpty() {
  uploadManager.resetUploadResults()
  uploadManager.state.uploadedFiles = 0
  uploadManager.state.totalFiles = 0
  if (mockState.enabled) {
    setMockView('drop')
  }
}

const isDryRunEnabled = ref(false)
const showReviewModal = ref(false)
const isScanningForReview = ref(false)
const isRescanningReview = ref(false)
const reviewIncludeSubfolders = ref(false)
const pendingReviewSummary = ref<ReviewSummary | null>(null)
const pendingReviewFiles = ref<string[]>([])
let reviewScanSeq = 0

async function runReviewScan(
  files: string[],
  isRescan = false,
  seq = ++reviewScanSeq,
  recursiveOverride?: boolean,
): Promise<ReviewSummary | null> {
  const summary = await tauriInvoke<ReviewSummary>('scan_for_review', {
    files,
    recursive: recursiveOverride,
  })
  if (seq !== reviewScanSeq) {
    return null
  }
  if (isRescan && summary) {
    pendingReviewSummary.value = summary
  }
  return summary
}

async function handleReviewToggleSubfolders(value: boolean) {
  if (isRescanningReview.value) return
  const prevValue = reviewIncludeSubfolders.value
  const seq = ++reviewScanSeq
  reviewIncludeSubfolders.value = value
  isRescanningReview.value = true
  try {
    await runReviewScan(pendingReviewFiles.value, true, seq, value)
  } catch (err) {
    if (seq === reviewScanSeq) {
      reviewIncludeSubfolders.value = prevValue
      toast.error(t('backup.toastScanFailed'), {
        description: err instanceof Error ? err.message : String(err),
      })
    }
    console.error('Failed to rescan with subfolder toggle:', err)
  } finally {
    if (seq === reviewScanSeq) {
      isRescanningReview.value = false
    }
  }
}

const isUploadBlocked = computed(() => uploadState.accountBlocked.isBlocked)

watch(isUploadBlocked, (blocked) => {
  if (blocked) {
    clearDragState()
  }
})

function notifyIfUploadBlocked(): boolean {
  if (!uploadManager.isUploadBlocked()) return false
  const reason = uploadState.accountBlocked.reason
  if (reason === 'RATE_LIMITED') {
    toast.warning(t('circuitBreaker.rateLimited'))
  } else if (reason === 'ACCOUNT_RESTRICTED') {
    toast.error(t('circuitBreaker.accountRestricted'))
  } else {
    toast.warning(t('circuitBreaker.signInRequired'))
  }
  return true
}

async function handleConfirmReview() {
  if (notifyIfUploadBlocked()) return
  showReviewModal.value = false
  const files = pendingReviewFiles.value
  pendingReviewFiles.value = []
  pendingReviewSummary.value = null

  if (!files || files.length === 0) return

  const queuedMidUpload = uploadState.isUploading
  if (!queuedMidUpload) {
    uploadManager.resetUploadResults()
    uploadManager.beginPreparation()
  } else {
    toast.info(t('backup.toastAddedToQueue'))
  }
  try {
    if (!queuedMidUpload) {
      if (albumTargetMode.value === 'auto') {
        await ConfigManager.SetAlbumName('')
        await ConfigManager.SetAlbumAutoMode(true)
      } else if (albumTargetMode.value === 'custom') {
        await ConfigManager.SetAlbumName(customAlbumName.value)
        await ConfigManager.SetAlbumAutoMode(false)
      } else {
        await ConfigManager.SetAlbumName('')
        await ConfigManager.SetAlbumAutoMode(false)
      }
    }
    await Events.Emit('startUpload', { files, dryRun: false, recursive: reviewIncludeSubfolders.value })
  } catch (error) {
    if (!queuedMidUpload) {
      uploadManager.endPreparation()
    }
    console.error('Failed to start backup:', error)
    toast.error(t('backup.toastStartFailed'), {
      description: error instanceof Error ? error.message : String(error),
    })
  }
}

function handleCancelReview() {
  reviewScanSeq++
  showReviewModal.value = false
  isRescanningReview.value = false
  pendingReviewFiles.value = []
  pendingReviewSummary.value = null
  uploadManager.cancelReviewScan().catch(() => {})
}

async function initiateUpload(files: string[]) {
  if (!files || files.length === 0) return
  if (notifyIfUploadBlocked()) return

  let cfg: Awaited<ReturnType<typeof ConfigManager.GetSettings>> | null = null
  try {
    cfg = await ConfigManager.GetSettings()
    isDryRunEnabled.value = !!cfg.dryRun
  } catch (err) {
    console.debug('Could not read settings before upload:', err)
  }

  if (isDryRunEnabled.value) {
    if (isScanningForReview.value) return
    const seq = ++reviewScanSeq
    let toastId: string | number | undefined
    try {
      isScanningForReview.value = true
      toastId = toast.loading(t('backup.toastCheckingFiles'))
      const initialRecursive = cfg?.recursive ? true : undefined
      const summary = await runReviewScan(files, false, seq, initialRecursive)
      if (seq !== reviewScanSeq) {
        return
      }
      if (!summary || summary.totalCount === 0) {
        toast.info(t('backup.toastNoMediaFound'))
        return
      }
      reviewIncludeSubfolders.value = Boolean(cfg?.recursive || summary.hasFolder)
      pendingReviewSummary.value = summary
      pendingReviewFiles.value = files
      showReviewModal.value = true
    } catch (err) {
      if (seq === reviewScanSeq) {
        console.error('Failed to scan files for review:', err)
        toast.error(t('backup.toastScanFailed'), {
          description: err instanceof Error ? err.message : String(err),
        })
      }
    } finally {
      if (toastId) toast.dismiss(toastId)
      isScanningForReview.value = false
    }
    return
  }

  // Direct upload when dry run is disabled
  const queuedMidUpload = uploadState.isUploading
  if (!queuedMidUpload) {
    uploadManager.resetUploadResults()
    // Show the indexing/preparation screen immediately — the backend scan,
    // classification and hashing can take several seconds for large batches.
    uploadManager.beginPreparation()
  } else {
    toast.info(t('backup.toastAddedToQueue'))
  }
  try {
    if (!queuedMidUpload) {
      if (albumTargetMode.value === 'auto') {
        await ConfigManager.SetAlbumName('')
        await ConfigManager.SetAlbumAutoMode(true)
      } else if (albumTargetMode.value === 'custom') {
        await ConfigManager.SetAlbumName(customAlbumName.value)
        await ConfigManager.SetAlbumAutoMode(false)
      } else {
        await ConfigManager.SetAlbumName('')
        await ConfigManager.SetAlbumAutoMode(false)
      }
    }
    await Events.Emit('startUpload', { files, dryRun: false })
  } catch (error) {
    if (!queuedMidUpload) {
      uploadManager.endPreparation()
    }
    console.error('Failed to start backup:', error)
    toast.error(t('backup.toastStartFailed'), {
      description: error instanceof Error ? error.message : String(error),
    })
  }
}

async function handleStartRealUpload() {
  if (notifyIfUploadBlocked()) return
  const candidatePaths = uploadState.results.success.map(item =>
    typeof item === 'string' ? item : item.path
  ).filter(Boolean)

  if (candidatePaths.length === 0) {
    toast.info(t('backup.toastNoNewFiles'))
    handleResetToEmpty()
    return
  }

  const queuedMidUpload = uploadState.isUploading
  if (!queuedMidUpload) {
    uploadManager.resetUploadResults()
    uploadManager.beginPreparation()
  } else {
    toast.info(t('backup.toastAddedToQueue'))
  }
  try {
    await Events.Emit('startUpload', { files: candidatePaths, dryRun: false })
  } catch (error) {
    if (!queuedMidUpload) {
      uploadManager.endPreparation()
    }
    console.error('Failed to start real backup:', error)
    toast.error(t('backup.toastStartFailed'), {
      description: error instanceof Error ? error.message : String(error),
    })
  }
}

// Navigation state: upload, folders, activity, accounts, settings, or about
export type LumenTab = 'upload' | 'folders' | 'activity' | 'accounts' | 'settings' | 'about' | 'developer'
const activeTab = ref<LumenTab>('upload')
const tabOrder = computed<readonly LumenTab[]>(() =>
  devOptionsState.unlocked
    ? ['upload', 'folders', 'activity', 'accounts', 'settings', 'about', 'developer']
    : ['upload', 'folders', 'activity', 'accounts', 'settings', 'about']
)
const _activeTabIndex = computed(() => {
  const idx = tabOrder.value.indexOf(activeTab.value)
  return idx >= 0 ? idx : 0
})

watch(() => devOptionsState.unlocked, (unlocked) => {
  if (!unlocked && activeTab.value === 'developer') {
    activeTab.value = 'upload'
  }
})

// Account chip popover menu state
const isAccountMenuOpen = ref(false)
const accountTriggerRef = ref<HTMLButtonElement | null>(null)
const accountChipContainerRef = ref<HTMLElement | null>(null)

function switchAccount(email: string) {
  displaySelectedOption.value = email
  isAccountMenuOpen.value = false
}

// Tablet & desktop window state
const { width: windowWidth } = useWindowSize()
const isSidebarCollapsedByUser = ref<boolean | null>(null)
const isSidebarExpanded = computed({
  get() {
    if (isSidebarCollapsedByUser.value !== null) {
      return !isSidebarCollapsedByUser.value
    }
    return windowWidth.value >= 860
  },
  set(val: boolean) {
    isSidebarCollapsedByUser.value = !val
  },
})

function _toggleSidebar() {
  isSidebarExpanded.value = !isSidebarExpanded.value
}

// Drag state for dual/triple drop zones
const isDraggingFiles = ref(false)

// Album upload flow state
const showAlbumInput = ref(false)
const pendingFiles = ref<string[]>([])
const pendingFileCount = ref(0)

const selectedOption = ref('')
const options = ref<string[]>([])
const accountNeedsTokenBinding = ref<Record<string, boolean>>({})
const albumNameOrKey = ref('')
const albumNickname = ref('')
const albumNicknames = ref<Record<string, string | undefined>>({})
const recentAlbums = ref<string[]>([])
const tokenBindingEmail = ref('')
const isExtractingTokenBinding = ref(false)
const isAccountSetupOpen = ref(false)
const showEditNameDialog = ref(false)
const logProblemCount = ref(0)

function openEditNameDialog() {
  if (!displaySelectedOption.value) return
  showEditNameDialog.value = true
}

// Album target selection state (Task 3)
type AlbumTargetMode = 'none' | 'auto' | 'custom'
const albumTargetMode = ref<AlbumTargetMode>('none')
const customAlbumName = ref('')
const showAlbumKeyHelp = ref(false)

const isInputAnAlbumKey = computed(() => {
  const trimmed = albumNameOrKey.value.trim()
  if (trimmed.startsWith('AF1Qip')) return true
  if (trimmed.startsWith('http://') || trimmed.startsWith('https://')) {
    return trimmed.includes('AF1Qip')
  }
  return false
})

watch(albumNameOrKey, (val) => {
  const trimmed = val.trim()
  if (trimmed.startsWith('AF1Qip') && albumNicknames.value[trimmed]) {
    albumNickname.value = albumNicknames.value[trimmed]
  }
})

const albumDisplayLabel = computed(() => {
  if (albumTargetMode.value === 'auto') {
    return t('dialogs.album.autoByFolder')
  }
  if (albumTargetMode.value === 'custom' && customAlbumName.value) {
    if (albumNicknames.value[customAlbumName.value]) {
      return albumNicknames.value[customAlbumName.value]
    }
    return customAlbumName.value
  }
  return t('dialogs.album.none')
})

const albumDialogCardRef = ref<HTMLElement | null>(null)
let albumModalSnapshot: { mode: AlbumTargetMode; name: string; customName: string; nickname: string } | null = null

function snapshotAlbumModalState() {
  if (!albumModalSnapshot) {
    albumModalSnapshot = {
      mode: albumTargetMode.value,
      name: albumNameOrKey.value,
      customName: customAlbumName.value,
      nickname: albumNickname.value,
    }
  }
}

function openAlbumPrompt() {
  snapshotAlbumModalState()
  albumNameOrKey.value = albumTargetMode.value === 'custom' ? customAlbumName.value : ''
  if (albumNameOrKey.value && albumNicknames.value[albumNameOrKey.value]) {
    albumNickname.value = albumNicknames.value[albumNameOrKey.value] || ''
  } else {
    albumNickname.value = ''
  }
  showAlbumInput.value = true
}

// Quality indicator state (Task 1)
const qualityModeLabel = computed(() => {
  if (preferencesState.useQuota) {
    return t('backup.countsToQuota')
  }
  if (preferencesState.saver) {
    return t('backup.storageSaver')
  }
  return t('backup.originalQuality')
})

// Activity page state (Task 4)
interface BatchSummaryItem {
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

const activityLogs = ref<LogEntry[]>([])
const activityProblems = ref<LogEntry[]>([])
const activityBatches = ref<BatchSummaryItem[]>([])
const activityFilterLevel = ref<'ALL' | 'INFO' | 'WARN' | 'ERROR'>('ALL')
const sessionProcessedCount = ref(0)
const sessionSkippedCount = ref(0)

const displayProcessedCount = computed(() => {
  if (mockState.enabled && sessionProcessedCount.value === 0) {
    return 170
  }
  return sessionProcessedCount.value
})

const displaySkippedCount = computed(() => {
  if (mockState.enabled && sessionSkippedCount.value === 0) {
    return 15
  }
  return sessionSkippedCount.value
})

const displayBatches = computed(() => {
  if (mockState.enabled && activityBatches.value.length === 0) {
    return mockBatches
  }
  return activityBatches.value
})

const selectedRunId = ref<string | null>(null)

function toggleRunExpand(runId: string) {
  selectedRunId.value = selectedRunId.value === runId ? null : runId
}

function getRunFiles(runId: string): LogEntry[] {
  const logs = (mockState.enabled && activityLogs.value.length === 0)
    ? mockLogEntries
    : activityLogs.value
  return logs.filter((l) => l.runId === runId && (l.fileName || l.filePath))
}

function formatFileSize(bytes?: number): string {
  if (!bytes || bytes <= 0) return ''
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
}

const displayProblems = computed(() => {
  if (mockState.enabled && activityProblems.value.length === 0) {
    return mockProblems
  }
  return activityProblems.value
})

function formatBatchName(name: string): string {
  if (name === 'Camera Roll 2026') return t('activity.mock.batchCameraRoll')
  if (name === 'Family Vacation') return t('activity.mock.batchVacation')
  return name
}

function formatBatchTimestamp(ts: string): string {
  if (ts === '10 mins ago') return t('activity.mock.tenMinsAgo')
  if (ts === '2 hours ago') return t('activity.mock.twoHoursAgo')
  return ts
}

function formatProblemMessage(prob: LogEntry): string {
  if (prob.reasonCode === 'FILE_UNREADABLE' || prob.userMessage?.includes('codec header')) {
    return t('activity.mock.problem1Message')
  }
  if (prob.reasonCode === 'RATE_LIMITED' || prob.userMessage?.includes('quota exceeded')) {
    return t('activity.mock.problem2Message')
  }
  if (prob.reasonCode === 'NETWORK_TIMEOUT' || prob.userMessage?.includes('locked by') || prob.userMessage?.includes('os error 11')) {
    return t('activity.mock.problem3Message')
  }
  if (prob.userMessage) {
    return formatErrorMessage(prob.userMessage, t)
  }
  return t('activity.issueRecorded')
}

function formatProblemAction(prob: LogEntry): string {
  if (prob.reasonCode === 'FILE_UNREADABLE' || prob.suggestedAction?.includes('RAW file')) {
    return t('activity.mock.problem1Action')
  }
  if (prob.reasonCode === 'RATE_LIMITED' || prob.suggestedAction?.includes('Storage Saver')) {
    return t('activity.mock.problem2Action')
  }
  if (prob.reasonCode === 'NETWORK_TIMEOUT' || prob.suggestedAction?.includes('Close other applications')) {
    return t('activity.mock.problem3Action')
  }
  return prob.suggestedAction || ''
}

const _displayLogs = computed(() => {
  let list = activityLogs.value
  if (mockState.enabled && list.length === 0) {
    list = mockLogEntries
  }
  if (activityFilterLevel.value === 'ALL') {
    return list
  }
  return list.filter(e => e.level?.toUpperCase() === activityFilterLevel.value)
})

async function loadActivityData() {
  try {
    const entries = await ConfigManager.GetLogEntries(200, 'ALL')
    sessionProcessedCount.value = 0
    sessionSkippedCount.value = 0
    if (entries && entries.length > 0) {
      activityLogs.value = entries
      activityProblems.value = entries.filter(e => e.level === 'WARN' || e.level === 'ERROR')
      logProblemCount.value = activityProblems.value.length

      const batchesMap = new Map<string, BatchSummaryItem & { _totalBytes: number; _maxDurationMs: number }>()
      for (const entry of entries) {
        if (!entry.runId) continue
        if (!batchesMap.has(entry.runId)) {
          batchesMap.set(entry.runId, {
            runId: entry.runId,
            name: entry.runId,
            timestamp: entry.timestamp ? new Date(entry.timestamp).toLocaleTimeString() : 'Recent',
            totalCount: 0,
            uploadedCount: 0,
            skippedCount: 0,
            failedCount: 0,
            duration: '--',
            sizeFormatted: '--',
            _totalBytes: 0,
            _maxDurationMs: 0,
          })
        }
        const b = batchesMap.get(entry.runId)!
        b.totalCount++
        if (entry.sizeBytes) {
          b._totalBytes += entry.sizeBytes
          b.sizeFormatted = `${(b._totalBytes / 1024 / 1024).toFixed(1)} MB`
        }
        if (entry.durationMs && entry.durationMs > b._maxDurationMs) {
          b._maxDurationMs = entry.durationMs
          b.duration = `${Math.round(b._maxDurationMs / 1000)}s`
        }
        if (entry.outcome === 'UPLOADED') {
          b.uploadedCount++
          sessionProcessedCount.value++
        } else if (entry.outcome === 'FAILED') {
          b.failedCount++
        } else if (entry.outcome?.startsWith('SKIPPED')) {
          b.skippedCount++
          sessionSkippedCount.value++
        }
      }
      activityBatches.value = Array.from(batchesMap.values()).map(({ _totalBytes, _maxDurationMs, ...batch }) => batch)
    } else {
      activityLogs.value = []
      activityProblems.value = []
      logProblemCount.value = 0
      activityBatches.value = []
    }
  } catch (err) {
    console.debug('Failed to load activity data:', err)
  }
}

async function clearProblems() {
  try {
    await ConfigManager.ClearProblemLogs()
  } catch (err) {
    console.warn('Failed to clear problems:', err)
  }
  activityProblems.value = []
  logProblemCount.value = 0
  activityLogs.value = activityLogs.value.filter(e => e.level !== 'WARN' && e.level !== 'ERROR')
  if (mockState.enabled) {
    mockProblems.splice(0, mockProblems.length)
  }
}

async function clearBackupHistory() {
  try {
    await ConfigManager.ClearLogEntries()
  } catch (err) {
    console.warn('Failed to clear backup history:', err)
    toast.error(t('settings.saveFailed'))
    return
  }
  activityBatches.value = []
  activityLogs.value = []
  activityProblems.value = []
  logProblemCount.value = 0
  sessionProcessedCount.value = 0
  sessionSkippedCount.value = 0
  if (mockState.enabled) {
    mockBatches.splice(0, mockBatches.length)
    mockProblems.splice(0, mockProblems.length)
  }
}

const removingAccount = ref('')
const showRemoveAccountConfirm = ref(false)
const accountToRemove = ref('')

function promptRemoveAccount(email: string) {
  accountToRemove.value = email
  showRemoveAccountConfirm.value = true
}

async function handleConfirmRemoveAccount(email: string) {
  const success = await removeCredentials(email)
  if (success) {
    showRemoveAccountConfirm.value = false
    accountToRemove.value = ''
  }
}
const isSettling = ref(false)
const settleStagger = ref(40)
const isSplashActive = ref(typeof window !== 'undefined' && !(window as unknown as { __LUMEN_LAUNCHED__?: boolean }).__LUMEN_LAUNCHED__)

const railLogoRotation = ref(0)

watch(themePulseCounter, () => {
  railLogoRotation.value += 360
})

function handleRailLogoClick() {
  railLogoRotation.value += 360
}

function onLaunchStart() {
  isSplashActive.value = true
}

function onLaunchSettle(stagger?: number) {
  if (typeof stagger === 'number') {
    settleStagger.value = stagger
  }
  isSettling.value = true
  const maxDelay = (settleStagger.value * 3) + 600
  setTimeout(() => {
    isSettling.value = false
  }, maxDelay)
}

function onLaunchFinish() {
  isSplashActive.value = false
}

watch(launchReplayTrigger, () => {
  isSplashActive.value = true
  isSettling.value = false
})

const displaySelectedOption = computed({
  get() {
    if (isDevMode() && mockState.enabled) {
      return mockState.currentView === 'empty' ? '' : mockState.account
    }
    return selectedOption.value
  },
  set(val: string) {
    if (isDevMode() && mockState.enabled) {
      mockState.account = val
    } else {
      selectedOption.value = val
    }
  },
})

const displayOptions = computed(() => {
  let list: string[] = (isDevMode() && mockState.enabled)
    ? (mockState.currentView === 'empty' ? [] : [...mockState.accounts])
    : [...options.value]
  const active = displaySelectedOption.value
  if (active && !list.includes(active)) {
    list = [active, ...list]
  }
  if (active && list.includes(active)) {
    return [active, ...list.filter((email) => email !== active)]
  }
  return list
})

// Avatar state
const customAvatar = ref<string | null>(null)
const avatarFileInput = ref<HTMLInputElement | null>(null)

function updateCustomAvatar(email: string) {
  customAvatar.value = getCustomAvatar(email)
}

watch(selectedOption, async (newValue) => {
  if (newValue) {
    // Switching to a different healthy account clears a per-account circuit breaker for another email
    if (
      uploadState.accountBlocked.isBlocked
      && uploadState.accountBlocked.email
      && uploadState.accountBlocked.email.toLowerCase() !== newValue.toLowerCase()
    ) {
      uploadManager.clearAccountBlocked()
    }
    updateCustomAvatar(newValue)
    try {
      await ConfigManager.SetSelected(newValue)
      await updateTokenBindingPrompt(newValue)
      albumNicknames.value = (await ConfigManager.GetAlbumNicknames(newValue)) || {}
      console.log('Successfully updated selected value:', newValue)
    } catch (error) {
      console.error('Failed to update selected value:', error)
      toast.error(t('accounts.toastSelectError'))
    }
  } else {
    tokenBindingEmail.value = ''
    customAvatar.value = null
    albumNicknames.value = {}
  }
})

watch(displaySelectedOption, (newValue) => {
  if (newValue) {
    updateCustomAvatar(newValue)
  } else {
    customAvatar.value = null
  }
})

watch(activeTab, async (newTab) => {
  if (newTab === 'upload') {
    await refreshPreferences()
  }
  await nextTick()
  const pane = document.querySelector<HTMLElement>(`.m3-tab-pane[data-tab="${newTab}"]`)
  if (pane) {
    pane.scrollTop = 0
  }
})

watch(
  () => mockState.currentView,
  (view) => {
    if (!isDevMode() || !mockState.enabled) return
    if (view === 'album') {
      snapshotAlbumModalState()
      pendingFiles.value = ['/mock/photo1.jpg', '/mock/photo2.jpg', '/mock/photo3.jpg']
      pendingFileCount.value = 3
      showAlbumInput.value = true
    } else {
      albumModalSnapshot = null
      showAlbumInput.value = false
      showAlbumKeyHelp.value = false
    }
  }
)

async function updateTokenBindingPrompt(email: string) {
  tokenBindingEmail.value = accountNeedsTokenBinding.value[email] ? email : ''
}

async function refreshCredentials() {
  try {
    const state = await ConfigManager.GetAccounts()
    const nextNeedsTokenBinding: Record<string, boolean> = {}
    const nextOptions = state.accounts.map((account) => {
      nextNeedsTokenBinding[account.email] = account.needsTokenBinding
      return account.email
    })

    if (state.selected && !nextOptions.includes(state.selected)) {
      nextOptions.push(state.selected)
    }

    accountNeedsTokenBinding.value = nextNeedsTokenBinding
    options.value = nextOptions
    selectedOption.value = state.selected || ''
    if (state.selected) {
      await updateTokenBindingPrompt(state.selected)
      updateCustomAvatar(state.selected)
    } else {
      tokenBindingEmail.value = ''
      customAvatar.value = null
    }
  } catch (error) {
    console.error('Failed to refresh Google accounts:', error)
    toast.error(t('accounts.toastRefreshError'), {
      description: error instanceof Error ? error.message : String(error),
    })
  }
}

async function addTokenBindingAliasFromADB() {
  if (!tokenBindingEmail.value) return
  if (isDevMode() && mockState.enabled) {
    toast.success(t('accounts.toastTokenKeyAdded'))
    tokenBindingEmail.value = ''
    return
  }

  isExtractingTokenBinding.value = true
  try {
    await ConfigManager.AddTokenBindingAliasFromADB(tokenBindingEmail.value)
    await refreshCredentials()
    tokenBindingEmail.value = ''
    toast.success(t('accounts.toastTokenKeyAdded'))
  } catch (error) {
    console.error('Failed to add token binding key:', error)
    toast.error(t('accounts.toastTokenKeyError'), {
      description: error instanceof Error ? error.message : String(error),
    })
  } finally {
    isExtractingTokenBinding.value = false
  }
}

const removeCredentials = async (email: string) => {
  if (removingAccount.value) {
    return false
  }

  if (isDevMode() && mockState.enabled) {
    mockState.accounts = mockState.accounts.filter((account) => account !== email)
    if (mockState.account === email) {
      mockState.account = mockState.accounts[0] || ''
    }
    toast.success(t('accounts.toastCredentialsRemovedMock'))
    return true
  }

  removingAccount.value = email
  try {
    await ConfigManager.RemoveCredentials(email)

    const removedSelectedAccount = selectedOption.value === email
    await refreshCredentials()
    if (removedSelectedAccount && options.value.length > 0 && !selectedOption.value) {
      selectedOption.value = options.value[0]
    }
    toast.success(t('accounts.toastCredentialsRemoved'))
    return true
  } catch (error) {
    console.error('Failed to remove credentials:', error)
    toast.error(t('accounts.toastCredentialsRemoveError'))
    return false
  } finally {
    removingAccount.value = ''
  }
}

function openAccountSetup() {
  isAccountSetupOpen.value = false
  nextTick(() => {
    isAccountSetupOpen.value = true
  })
}

const handleCopyClick = () => {
  uploadManager.copyResultsAsJson()
  copyButtonText.value = 'Copied!'
  setTimeout(() => (copyButtonText.value = 'Copy as JSON'), 1000)
}

// Drop zone element & drag state
const dropZoneRef = ref<HTMLElement | null>(null)
let dropObserver: MutationObserver | null = null
let dragCounter = 0
let isNativeDragging = false

function hasDragFiles(e: DragEvent): boolean {
  if (!e.dataTransfer) return false
  const types = e.dataTransfer.types
  if (!types || types.length === 0) return true
  for (let i = 0; i < types.length; i++) {
    const t = types[i]
    if (t === 'Files' || t === 'text/uri-list' || t === 'application/x-moz-file' || t === 'File') {
      return true
    }
  }
  return false
}

function clearDragState() {
  dragCounter = 0
  isNativeDragging = false
  isDraggingFiles.value = false
}

const onDragEnter = (e: DragEvent) => {
  if (!hasDragFiles(e)) return
  e.preventDefault()
  if (uploadManager.isUploadBlocked()) {
    if (e.dataTransfer) e.dataTransfer.dropEffect = 'none'
    clearDragState()
    return
  }
  dragCounter++
  isNativeDragging = true
  isDraggingFiles.value = true
}

const onDragOver = (e: DragEvent) => {
  if (!hasDragFiles(e)) return
  e.preventDefault()
  if (uploadManager.isUploadBlocked()) {
    if (e.dataTransfer) e.dataTransfer.dropEffect = 'none'
    clearDragState()
    return
  }
  if (e.dataTransfer) {
    e.dataTransfer.dropEffect = 'copy'
  }
  isNativeDragging = true
  isDraggingFiles.value = true
}

const onDragLeave = (e: DragEvent) => {
  if (!hasDragFiles(e)) return
  e.preventDefault()
  dragCounter = Math.max(0, dragCounter - 1)

  const outOfBounds =
    (e.clientX !== 0 || e.clientY !== 0) &&
    (e.clientX <= 0 || e.clientY <= 0 || e.clientX >= window.innerWidth || e.clientY >= window.innerHeight)

  if (dragCounter <= 0 || outOfBounds) {
    clearDragState()
  }
}

const onDrop = (e?: DragEvent) => {
  if (e) e.preventDefault()
  clearDragState()
}

const onDropZoneDragEnter = (e: DragEvent) => {
  if (!hasDragFiles(e)) return
  e.preventDefault()
  if (uploadManager.isUploadBlocked()) {
    if (e.dataTransfer) e.dataTransfer.dropEffect = 'none'
    clearDragState()
    return
  }
  isNativeDragging = true
  isDraggingFiles.value = true
}

const onDropZoneDragOver = (e: DragEvent) => {
  if (!hasDragFiles(e)) return
  e.preventDefault()
  if (uploadManager.isUploadBlocked()) {
    if (e.dataTransfer) e.dataTransfer.dropEffect = 'none'
    clearDragState()
    return
  }
  if (e.dataTransfer) {
    e.dataTransfer.dropEffect = 'copy'
  }
  isNativeDragging = true
  isDraggingFiles.value = true
}

const onDropZoneDragLeave = (e: DragEvent) => {
  e.preventDefault()
  const current = e.currentTarget as HTMLElement | null
  const related = e.relatedTarget as Node | null
  if (current && related && current.contains(related)) return
  if (dragCounter <= 0 && !isNativeDragging) {
    clearDragState()
  }
}

const onWindowMouseMove = (e: MouseEvent) => {
  if (isDraggingFiles.value && e.buttons === 0) {
    clearDragState()
  }
}

async function handleFilesDropped(files: string[], dropZone = 'regular') {
  if (!files || files.length === 0) return

  if (
    showReviewModal.value ||
    showAlbumInput.value ||
    showEditNameDialog.value ||
    showRemoveAccountConfirm.value
  ) {
    return
  }

  if (isDevMode() && mockState.enabled) {
    if (activeTab.value !== 'upload') return
    if (dropZone === 'album') {
      snapshotAlbumModalState()
      pendingFiles.value = files
      pendingFileCount.value = files.length
      showAlbumInput.value = true
    } else {
      mockState.currentView = 'uploading'
    }
    return
  }

  if (activeTab.value !== 'upload' || displayOptions.value.length === 0) {
    return
  }

  if (notifyIfUploadBlocked()) {
    return
  }

  if (dropZone === 'album') {
    snapshotAlbumModalState()
    pendingFiles.value = files
    pendingFileCount.value = files.length
    showAlbumInput.value = true
  } else {
    await initiateUpload(files)
  }
}

const onDropZoneDrop = (e: DragEvent) => {
  e.preventDefault()
  dragCounter = 0
  isNativeDragging = false
  isDraggingFiles.value = false
  if (notifyIfUploadBlocked()) return
  if (e.dataTransfer?.files && e.dataTransfer.files.length > 0) {
    const fileList = Array.from(e.dataTransfer.files)
    const paths = fileList.map((f: any) => f.path).filter(Boolean)
    if (paths.length > 0) {
      handleFilesDropped(paths, 'regular')
    }
  }
}

async function handleCancelIndexing() {
  if (mockState.enabled && mockState.currentView === 'indexing') {
    setMockView('drop')
    return
  }
  await uploadManager.cancelScan()
}

watch(dropZoneRef, (el) => {
  if (dropObserver) {
    dropObserver.disconnect()
    dropObserver = null
  }
  if (el) {
    dropObserver = new MutationObserver(() => {
      const isTargetActive = el.classList.contains('file-drop-target-active') || false
      if (isTargetActive) {
        isDraggingFiles.value = true
      } else if (!isNativeDragging) {
        isDraggingFiles.value = false
      }
    })
    dropObserver.observe(el, { attributes: true, attributeFilter: ['class'] })
  }
})

// Album upload confirmation
async function loadRecentAlbums() {
  try {
    recentAlbums.value = (await ConfigManager.GetRecentAlbums()) || []
    if (selectedOption.value) {
      albumNicknames.value = (await ConfigManager.GetAlbumNicknames(selectedOption.value)) || {}
    }
  } catch (err) {
    console.error('Failed to load recent albums', err)
  }
}

function onSelectRecentAlbum(recent: string) {
  albumNameOrKey.value = recent
  albumNickname.value = albumNicknames.value[recent] || ''
  albumTargetMode.value = 'custom'
}

async function removeRecentAlbum(name: string, e: Event) {
  e.stopPropagation()
  await ConfigManager.RemoveRecentAlbum(name)
  await loadRecentAlbums()
}

function parseAlbumInput(input: string): { keyOrName: string; error?: string } {
  const trimmed = input.trim()
  if (!trimmed) return { keyOrName: '' }

  // 1. Raw album key (starts with AF1Qip)
  if (trimmed.startsWith('AF1Qip')) {
    const key = trimmed.split(/[?#/& \t\n\r]/)[0]
    return { keyOrName: key }
  }

  // 2. HTTP or HTTPS link
  if (trimmed.startsWith('http://') || trimmed.startsWith('https://')) {
    const idx = trimmed.indexOf('AF1Qip')
    if (idx === -1) {
      return {
        keyOrName: '',
        error: 'Invalid Google Photos album link. Expected an album URL with a valid album key (starts with AF1Qip).'
      }
    }
    const key = trimmed.slice(idx).split(/[?#/& \t\n\r]/)[0]
    if (key.length <= 6) {
      return {
        keyOrName: '',
        error: 'Invalid Google Photos album link. Extracted key is malformed.'
      }
    }
    return { keyOrName: key }
  }

  // 3. Regular album name
  return { keyOrName: trimmed }
}

const confirmAlbumUpload = async () => {
  const rawInput = albumNameOrKey.value.trim()
  if (albumTargetMode.value === 'custom' && !rawInput) {
    return
  }
  const parsed = parseAlbumInput(rawInput)
  if (parsed.error) {
    toast.error(parsed.error)
    return
  }

  const chosenAlbum = parsed.keyOrName
  if (chosenAlbum) {
    albumTargetMode.value = 'custom'
    customAlbumName.value = chosenAlbum
    if (chosenAlbum.startsWith('AF1Qip') && albumNickname.value.trim() && selectedOption.value) {
      await ConfigManager.SetAlbumNickname(selectedOption.value, chosenAlbum, albumNickname.value.trim())
      albumNicknames.value[chosenAlbum] = albumNickname.value.trim()
    }
    await ConfigManager.AddRecentAlbum(chosenAlbum)
    await ConfigManager.SetAlbumName(chosenAlbum)
    await ConfigManager.SetAlbumAutoMode(false)
  } else if (albumTargetMode.value === 'auto') {
    await ConfigManager.SetAlbumName('')
    await ConfigManager.SetAlbumAutoMode(true)
  } else {
    albumTargetMode.value = 'none'
    customAlbumName.value = ''
    await ConfigManager.SetAlbumName('')
    await ConfigManager.SetAlbumAutoMode(false)
  }

  albumModalSnapshot = null
  showAlbumInput.value = false
  showAlbumKeyHelp.value = false
  albumNickname.value = ''

  if (isDevMode() && mockState.enabled) {
    if (pendingFiles.value.length > 0) {
      pendingFiles.value = []
      pendingFileCount.value = 0
      albumNameOrKey.value = ''
      albumNickname.value = ''
      mockState.currentView = 'uploading'
      uploadManager.state.isUploading = true
    } else {
      toast.success(t('backup.toastTargetAlbumSet', { name: albumDisplayLabel.value }))
    }
    return
  }

  if (pendingFiles.value.length > 0) {
    const toUpload = pendingFiles.value
    pendingFiles.value = []
    pendingFileCount.value = 0
    albumNameOrKey.value = ''
    albumNickname.value = ''
    await initiateUpload(toUpload)
  } else {
    toast.success(t('backup.toastTargetAlbumSet', { name: albumDisplayLabel.value }))
  }
}

const cancelAlbumUpload = () => {
  showAlbumInput.value = false
  showAlbumKeyHelp.value = false
  pendingFiles.value = []
  pendingFileCount.value = 0
  if (albumModalSnapshot) {
    albumTargetMode.value = albumModalSnapshot.mode
    albumNameOrKey.value = albumModalSnapshot.name
    customAlbumName.value = albumModalSnapshot.customName
    albumNickname.value = albumModalSnapshot.nickname
    albumModalSnapshot = null
  } else {
    albumNameOrKey.value = ''
    albumNickname.value = ''
  }
}

useDialogFocusTrap(() => showAlbumInput.value, albumDialogCardRef, {
  onEscape: cancelAlbumUpload,
})

async function onUploadFolderFromSettings(folderPath: string) {
  activeTab.value = 'upload'
  await initiateUpload([folderPath])
}

const isPickingMedia = ref(false)

async function handleAccountAdded() {
  uploadManager.clearAccountBlocked()
  await refreshCredentials()
}

async function handlePickFiles() {
  if (isPickingMedia.value || notifyIfUploadBlocked()) return
  isPickingMedia.value = true
  try {
    if (isDevMode() && mockState.enabled) {
      mockState.currentView = 'uploading'
      uploadManager.state.isUploading = true
      return
    }
    const files = await ConfigManager.PickUploadFiles()
    if (files && files.length > 0) {
      await initiateUpload(files)
    }
  } catch (err) {
    console.error('Failed to pick files:', err)
  } finally {
    isPickingMedia.value = false
  }
}

async function handlePickFolder() {
  if (isPickingMedia.value || notifyIfUploadBlocked()) return
  isPickingMedia.value = true
  try {
    if (isDevMode() && mockState.enabled) {
      mockState.currentView = 'uploading'
      uploadManager.state.isUploading = true
      return
    }
    const folder = await ConfigManager.PickUploadFolder()
    if (folder) {
      await initiateUpload([folder])
    }
  } catch (err) {
    console.error('Failed to pick folder:', err)
  } finally {
    isPickingMedia.value = false
  }
}

async function handleRetryAll() {
  if (notifyIfUploadBlocked()) return
  if (isDevMode() && mockState.enabled) {
    mockState.currentView = 'uploading'
    uploadManager.state.isUploading = true
    return
  }
  await uploadManager.retryFailed()
}

async function handleRetryItem(filePath: string) {
  if (notifyIfUploadBlocked()) return
  if (isDevMode() && mockState.enabled) {
    mockState.currentView = 'uploading'
    uploadManager.state.isUploading = true
    return
  }
  await uploadManager.retryFailed([filePath])
}

const albumErrorHandler = (e: Event) => {
  const event = e as CustomEvent<{ AlbumName: string; Error: string }>
  const { AlbumName, Error } = event.detail
  if (Error.includes('404')) {
    toast.error(t('backup.toastAlbumNotFound'), {
      description: t('backup.toastAlbumNotFoundDesc', { name: AlbumName }),
    })
  } else {
    toast.error(t('backup.toastAlbumCreateError'), {
      description: `Album "${AlbumName}": ${Error}`,
    })
  }
}

const uploadEmptyHandler = () => {
  toast.info(t('backup.toastNoMediaFound'))
}

const uploadErrorHandler = (e: Event) => {
  const event = e as CustomEvent<{ FileName: string; Message: string }>
  const { FileName, Message } = event.detail
  const errorMessage = Message.replace(/^Error:\s*/, '')
  toast.error(FileName ? t('backup.toastBackupFailedFile', { name: FileName }) : t('backup.toastBackupFailed'), {
    description: errorMessage,
    duration: 10000,
    important: true,
  })
}

watch(showAlbumInput, async (isOpen) => {
  if (isOpen) {
    await loadRecentAlbums()
  }
})

async function onAvatarFileSelected(event: Event) {
  const target = event.target as HTMLInputElement
  const file = target.files?.[0]
  if (!file || !displaySelectedOption.value) return

  try {
    const resizedDataUrl = await processImageFile(file)
    saveCustomAvatar(displaySelectedOption.value, resizedDataUrl)
    customAvatar.value = resizedDataUrl
    toast.success(t('accounts.toastPhotoUpdated'))
  } catch (err) {
    console.error('Failed to update avatar:', err)
    toast.error(t('accounts.toastPhotoError'))
  } finally {
    target.value = ''
  }
}

function triggerAvatarUpload() {
  if (displaySelectedOption.value && avatarFileInput.value) {
    avatarFileInput.value.click()
  }
}

let onGlobalKeydown: ((e: KeyboardEvent) => void) | null = null
const startupUpdateInfo = ref<UpdateInfo | null>(null)
const showStartupUpdateModal = ref(false)
const eventUnlisteners: Array<() => void> = []
let isAppUnmounted = false

onMounted(async () => {
  await detectDebugBuild()
  if (isAppUnmounted) return
  await refreshCredentials()
  if (isAppUnmounted) return
  await refreshPreferences()
  if (isAppUnmounted) return
  await loadActivityData()
  if (isAppUnmounted) return
  try {
    const cfg = await ConfigManager.GetSettings()
    if (isAppUnmounted) return
    if (cfg) {
      isSaverMode.value = !!cfg.saver
      isDryRunEnabled.value = !!cfg.dryRun
      if (cfg.locale) {
        setLocale(cfg.locale)
      }
    }
  } catch {
    // Ignore in test/mock environment
  }
  if (isAppUnmounted) return
  isAppReady.value = true
  try {
    Events.Emit('app:ready')
  } catch {
    // Ignore in non-Wails environment
  }

  document.addEventListener('dragenter', onDragEnter)
  document.addEventListener('dragleave', onDragLeave)
  document.addEventListener('dragover', onDragOver)
  document.addEventListener('drop', onDrop)
  window.addEventListener('dragend', clearDragState)
  window.addEventListener('blur', clearDragState)
  window.addEventListener('mousemove', onWindowMouseMove)
  window.addEventListener('pointerdown', clearDragState)
  window.addEventListener('albumError', albumErrorHandler)
  window.addEventListener('uploadError', uploadErrorHandler)
  window.addEventListener('uploadEmpty', uploadEmptyHandler)

  eventUnlisteners.push(
    Events.On('folder-watch:detected', (event: any) => {
      const payload = event?.data ?? event
      const count = payload?.count || (Array.isArray(payload?.files) ? payload.files.length : 1)
      toast.info(t('backup.toastAutoWatchDetected', { count }))
    }),
    Events.On('app:update-available', (event: { data: UpdateInfo }) => {
      void refreshLastUpdateCheck()
      if (event?.data?.hasUpdate) {
        startupUpdateInfo.value = event.data
        showStartupUpdateModal.value = true
      }
    }),
  )

  onGlobalKeydown = (e: KeyboardEvent) => {
    if (e.key === 'F12' || (e.ctrlKey && e.shiftKey && (e.key === 'I' || e.key === 'i'))) {
      e.preventDefault()
      ConfigManager.ToggleDevTools()
      return
    }
    if (e.key === 'Escape') {
      if (isDraggingFiles.value) {
        e.stopPropagation()
        clearDragState()
        return
      }
      if (isAccountMenuOpen.value) {
        e.stopPropagation()
        isAccountMenuOpen.value = false
        return
      }
      if (showEditNameDialog.value) {
        e.stopPropagation()
        showEditNameDialog.value = false
        return
      }
      if (showAlbumInput.value) {
        e.stopPropagation()
        cancelAlbumUpload()
      }
    }
  }
  window.addEventListener('keydown', onGlobalKeydown)

  ConfigManager.GetProblemLogs().then(problems => {
    logProblemCount.value = problems?.length || 0
  }).catch(err => {
    console.debug('Failed to get problem logs on startup', err)
  })

  eventUnlisteners.push(
    Events.On('log:entry', (event: { data: LogEntry }) => {
      const entry = event.data
      if (!entry) return
      activityLogs.value.unshift(entry)
      if (entry.level === 'WARN' || entry.level === 'ERROR') {
        logProblemCount.value++
        activityProblems.value.unshift(entry)
      }
      if (entry.outcome === 'UPLOADED') {
        sessionProcessedCount.value++
      } else if (entry.outcome?.startsWith('SKIPPED')) {
        sessionSkippedCount.value++
      }
      if (entry.runId) {
        let batch = activityBatches.value.find(b => b.runId === entry.runId) as
          | (BatchSummaryItem & { _totalBytes?: number; _maxDurationMs?: number })
          | undefined
        if (!batch) {
          batch = {
            runId: entry.runId,
            name: entry.runId,
            timestamp: new Date().toLocaleTimeString(),
            totalCount: 0,
            uploadedCount: 0,
            skippedCount: 0,
            failedCount: 0,
            duration: '--',
            sizeFormatted: '--',
            _totalBytes: 0,
            _maxDurationMs: 0,
          }
          activityBatches.value.unshift(batch)
        }
        batch.totalCount++
        if (entry.sizeBytes) {
          batch._totalBytes = (batch._totalBytes || 0) + entry.sizeBytes
          batch.sizeFormatted = `${(batch._totalBytes / 1024 / 1024).toFixed(1)} MB`
        }
        if (entry.durationMs && entry.durationMs > (batch._maxDurationMs || 0)) {
          batch._maxDurationMs = entry.durationMs
          batch.duration = `${Math.round(batch._maxDurationMs / 1000)}s`
        }
        if (entry.outcome === 'UPLOADED') {
          batch.uploadedCount++
        } else if (entry.outcome === 'FAILED') {
          batch.failedCount++
        } else if (entry.outcome?.startsWith('SKIPPED')) {
          batch.skippedCount++
        }
      }
    }),

    Events.On('file-drag-enter', () => {
      if (uploadManager.isUploadBlocked()) {
        clearDragState()
        return
      }
      if (activeTab.value === 'upload' && displayOptions.value.length > 0) {
        isNativeDragging = true
        isDraggingFiles.value = true
      }
    }),

    Events.On('files-dropped', async (event: { data: { files: string[]; dropZone: string } }) => {
      isDraggingFiles.value = false
      dragCounter = 0
      isNativeDragging = false
      if (notifyIfUploadBlocked()) return
      await handleFilesDropped(event.data.files, event.data.dropZone)
    }),

    Events.On('file-drag-cancelled', () => {
      clearDragState()
    }),
  )
})

onUnmounted(() => {
  isAppUnmounted = true
  for (const unlisten of eventUnlisteners) {
    unlisten()
  }
  eventUnlisteners.length = 0
  document.removeEventListener('dragenter', onDragEnter)
  document.removeEventListener('dragleave', onDragLeave)
  document.removeEventListener('dragover', onDragOver)
  document.removeEventListener('drop', onDrop)
  window.removeEventListener('dragend', clearDragState)
  window.removeEventListener('blur', clearDragState)
  window.removeEventListener('mousemove', onWindowMouseMove)
  window.removeEventListener('pointerdown', clearDragState)
  window.removeEventListener('albumError', albumErrorHandler)
  window.removeEventListener('uploadError', uploadErrorHandler)
  window.removeEventListener('uploadEmpty', uploadEmptyHandler)
  if (onGlobalKeydown) {
    window.removeEventListener('keydown', onGlobalKeydown)
  }
  if (dropObserver) {
    dropObserver.disconnect()
    dropObserver = null
  }
})
</script>

<template>
  <main
    class="relative flex h-full w-full flex-col min-[600px]:flex-row overflow-hidden select-none bg-[var(--md-sys-color-surface)] text-[var(--md-sys-color-on-surface)]"
    style="--wails-draggable: drag"
  >
    <!-- Navigation Rail (M3 Expressive Style, visible at width >= 600px on surface-container) -->
    <nav
      class="hidden min-[600px]:flex h-full w-24 shrink-0 flex-col items-center justify-between bg-[var(--md-sys-color-surface-container)] py-4 px-2 select-none z-20"
      style="contain: layout style; --wails-draggable: drag"
      :aria-label="t('nav.ariaLabel')"
    >
      <!-- Top App Mark & Rail Items -->
      <div
        class="flex w-full flex-col items-center gap-2.5"
        style="--wails-draggable: none"
      >
        <!-- Lumen Brand Mark -->
        <div
          id="rail-app-logo"
          class="m3-rail-logo flex size-11 shrink-0 items-center justify-center cursor-pointer mb-1 bg-transparent select-none"
          :class="isSplashActive ? 'opacity-0' : 'opacity-100'"
          :style="{
            transform: `rotate(${railLogoRotation}deg)`,
            transformOrigin: 'center center',
          }"
          title="Lumen • Google Photos Desktop"
          :aria-label="t('nav.appAriaLabel')"
          @click="handleRailLogoClick"
        >
          <LumenLogo :size="44" />
        </div>

        <!-- 1. Backup Item -->
        <button
          type="button"
          data-nav-tab="upload"
          class="m3-nav-rail-btn nav-rail-item group relative flex flex-col items-center justify-center w-full min-h-12 py-1.5 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--md-sys-color-primary)] rounded-[var(--md-sys-shape-corner-medium)]"
          :title="t('nav.backup')"
          :aria-label="t('nav.backup')"
          :aria-current="activeTab === 'upload' ? 'page' : undefined"
          @click="activeTab = 'upload'"
        >
          <div
            class="m3-nav-pill flex items-center justify-center w-14 h-8 rounded-full"
            :class="activeTab === 'upload'
              ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
              : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)]/50 group-hover:text-[var(--md-sys-color-on-surface)]'"
          >
            <M3Icon
              name="cloud_upload"
              :filled="activeTab === 'upload'"
              :size="24"
            />
          </div>
          <div
            class="m3-nav-label-wrap overflow-hidden flex justify-center items-center"
            :class="activeTab === 'upload' ? 'max-h-6 opacity-100 mt-1' : 'max-h-0 opacity-0 mt-0 pointer-events-none'"
          >
            <span class="m3-rail-label text-center whitespace-nowrap text-xs font-bold text-[var(--md-sys-color-on-surface)]">
              {{ t('nav.backup') }}
            </span>
          </div>
        </button>

        <!-- 2. Folders Item -->
        <button
          type="button"
          data-nav-tab="folders"
          class="m3-nav-rail-btn nav-rail-item group relative flex flex-col items-center justify-center w-full min-h-12 py-1.5 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--md-sys-color-primary)] rounded-[var(--md-sys-shape-corner-medium)]"
          :title="t('nav.folders')"
          :aria-label="t('nav.folders')"
          :aria-current="activeTab === 'folders' ? 'page' : undefined"
          @click="activeTab = 'folders'"
        >
          <div
            class="m3-nav-pill flex items-center justify-center w-14 h-8 rounded-full"
            :class="activeTab === 'folders'
              ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
              : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)]/50 group-hover:text-[var(--md-sys-color-on-surface)]'"
          >
            <M3Icon
              name="folder"
              :filled="activeTab === 'folders'"
              :size="24"
            />
          </div>
          <div
            class="m3-nav-label-wrap overflow-hidden flex justify-center items-center"
            :class="activeTab === 'folders' ? 'max-h-6 opacity-100 mt-1' : 'max-h-0 opacity-0 mt-0 pointer-events-none'"
          >
            <span class="m3-rail-label text-center whitespace-nowrap text-xs font-bold text-[var(--md-sys-color-on-surface)]">
              {{ t('nav.folders') }}
            </span>
          </div>
        </button>

        <!-- 3. Activity Item -->
        <button
          type="button"
          data-nav-tab="activity"
          class="m3-nav-rail-btn nav-rail-item group relative flex flex-col items-center justify-center w-full min-h-12 py-1.5 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--md-sys-color-primary)] rounded-[var(--md-sys-shape-corner-medium)]"
          :title="t('nav.activity')"
          :aria-label="t('nav.activity')"
          :aria-current="activeTab === 'activity' ? 'page' : undefined"
          @click="activeTab = 'activity'"
        >
          <div
            class="m3-nav-pill relative flex items-center justify-center w-14 h-8 rounded-full"
            :class="activeTab === 'activity'
              ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
              : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)]/50 group-hover:text-[var(--md-sys-color-on-surface)]'"
          >
            <M3Icon
              name="list_alt"
              :filled="activeTab === 'activity'"
              :size="24"
            />
            <span
              v-if="logProblemCount > 0"
              class="absolute -top-0.5 right-2 flex size-3.5 items-center justify-center rounded-full bg-[var(--md-sys-color-error)] m3-badge-label text-[var(--md-sys-color-on-error)] shadow-xs"
            >
              {{ logProblemCount > 9 ? '9+' : logProblemCount }}
            </span>
          </div>
          <div
            class="m3-nav-label-wrap overflow-hidden flex justify-center items-center"
            :class="activeTab === 'activity' ? 'max-h-6 opacity-100 mt-1' : 'max-h-0 opacity-0 mt-0 pointer-events-none'"
          >
            <span class="m3-rail-label text-center whitespace-nowrap text-xs font-bold text-[var(--md-sys-color-on-surface)]">
              {{ t('nav.activity') }}
            </span>
          </div>
        </button>

        <!-- 4. Accounts Item -->
        <button
          type="button"
          data-nav-tab="accounts"
          class="m3-nav-rail-btn nav-rail-item group relative flex flex-col items-center justify-center w-full min-h-12 py-1.5 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--md-sys-color-primary)] rounded-[var(--md-sys-shape-corner-medium)]"
          :title="t('nav.accounts')"
          :aria-label="t('nav.accounts')"
          :aria-current="activeTab === 'accounts' ? 'page' : undefined"
          @click="activeTab = 'accounts'"
        >
          <div
            class="m3-nav-pill flex items-center justify-center w-14 h-8 rounded-full"
            :class="activeTab === 'accounts'
              ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
              : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)]/50 group-hover:text-[var(--md-sys-color-on-surface)]'"
          >
            <M3Icon
              name="manage_accounts"
              :filled="activeTab === 'accounts'"
              :size="24"
            />
          </div>
          <div
            class="m3-nav-label-wrap overflow-hidden flex justify-center items-center"
            :class="activeTab === 'accounts' ? 'max-h-6 opacity-100 mt-1' : 'max-h-0 opacity-0 mt-0 pointer-events-none'"
          >
            <span class="m3-rail-label text-center whitespace-nowrap text-xs font-bold text-[var(--md-sys-color-on-surface)]">
              {{ t('nav.accounts') }}
            </span>
          </div>
        </button>

        <!-- 5. Settings Item -->
        <button
          type="button"
          data-nav-tab="settings"
          class="m3-nav-rail-btn nav-rail-item group relative flex flex-col items-center justify-center w-full min-h-12 py-1.5 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--md-sys-color-primary)] rounded-[var(--md-sys-shape-corner-medium)]"
          :title="t('nav.settings')"
          :aria-label="t('nav.settings')"
          :aria-current="activeTab === 'settings' ? 'page' : undefined"
          @click="activeTab = 'settings'"
        >
          <div
            class="m3-nav-pill flex items-center justify-center w-14 h-8 rounded-full"
            :class="activeTab === 'settings'
              ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
              : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)]/50 group-hover:text-[var(--md-sys-color-on-surface)]'"
          >
            <M3Icon
              name="settings"
              :filled="activeTab === 'settings'"
              :size="24"
            />
          </div>
          <div
            class="m3-nav-label-wrap overflow-hidden flex justify-center items-center"
            :class="activeTab === 'settings' ? 'max-h-6 opacity-100 mt-1' : 'max-h-0 opacity-0 mt-0 pointer-events-none'"
          >
            <span class="m3-rail-label text-center whitespace-nowrap text-xs font-bold text-[var(--md-sys-color-on-surface)]">
              {{ t('nav.settings') }}
            </span>
          </div>
        </button>

        <!-- 6. About Item -->
        <button
          type="button"
          data-nav-tab="about"
          class="m3-nav-rail-btn nav-rail-item group relative flex flex-col items-center justify-center w-full min-h-12 py-1.5 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--md-sys-color-primary)] rounded-[var(--md-sys-shape-corner-medium)]"
          :title="t('nav.about')"
          :aria-label="t('nav.about')"
          :aria-current="activeTab === 'about' ? 'page' : undefined"
          @click="activeTab = 'about'"
        >
          <div
            class="m3-nav-pill flex items-center justify-center w-14 h-8 rounded-full"
            :class="activeTab === 'about'
              ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
              : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)]/50 group-hover:text-[var(--md-sys-color-on-surface)]'"
          >
            <M3Icon
              name="info"
              :filled="activeTab === 'about'"
              :size="24"
            />
          </div>
          <div
            class="m3-nav-label-wrap overflow-hidden flex justify-center items-center"
            :class="activeTab === 'about' ? 'max-h-6 opacity-100 mt-1' : 'max-h-0 opacity-0 mt-0 pointer-events-none'"
          >
            <span class="m3-rail-label text-center whitespace-nowrap text-xs font-bold text-[var(--md-sys-color-on-surface)]">
              {{ t('nav.about') }}
            </span>
          </div>
        </button>

        <!-- 7. Developer Item (Visible only when unlocked) -->
        <button
          v-if="devOptionsState.unlocked"
          type="button"
          class="m3-nav-rail-btn nav-rail-item group relative flex flex-col items-center justify-center w-full min-h-12 py-1.5 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--md-sys-color-primary)] rounded-[var(--md-sys-shape-corner-medium)]"
          :title="t('nav.developer')"
          :aria-label="t('nav.developer')"
          :aria-current="activeTab === 'developer' ? 'page' : undefined"
          @click="activeTab = 'developer'"
        >
          <div
            class="m3-nav-pill flex items-center justify-center w-14 h-8 rounded-full"
            :class="activeTab === 'developer'
              ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
              : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)]/50 group-hover:text-[var(--md-sys-color-on-surface)]'"
          >
            <M3Icon
              name="terminal"
              :filled="activeTab === 'developer'"
              :size="24"
            />
          </div>
          <div
            class="m3-nav-label-wrap overflow-hidden flex justify-center items-center"
            :class="activeTab === 'developer' ? 'max-h-6 opacity-100 mt-1' : 'max-h-0 opacity-0 mt-0 pointer-events-none'"
          >
            <span class="m3-rail-label text-center whitespace-nowrap text-xs font-bold text-[var(--md-sys-color-on-surface)]">
              {{ t('nav.developer') }}
            </span>
          </div>
        </button>
      </div>

      <!-- Bottom: Small Account Chip & Popover Menu -->
      <div
        ref="accountChipContainerRef"
        class="relative flex w-full flex-col items-center justify-center px-2"
        style="--wails-draggable: none"
      >
        <!-- Hidden file input for custom avatar uploading -->
        <input
          ref="avatarFileInput"
          type="file"
          accept="image/*"
          class="hidden"
          :aria-label="t('accounts.uploadPhotoAria')"
          @change="onAvatarFileSelected"
        >

        <!-- Small Account Chip (Avatar only) -->
        <button
          ref="accountTriggerRef"
          type="button"
          class="m3-avatar-trigger group relative flex size-12 items-center justify-center rounded-full bg-[var(--md-sys-color-surface-container-high)] p-0.5 hover:bg-[var(--md-sys-color-surface-container-highest)] hover:scale-105 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--md-sys-color-primary)]"
          :class="isAccountMenuOpen
            ? 'ring-2 ring-[var(--md-sys-color-primary)] ring-offset-2 ring-offset-[var(--md-sys-color-surface-container)]'
            : ''"
          :title="displaySelectedOption ? `${t('accounts.activeAccount')}: ${displaySelectedOption}` : t('accounts.noAccountSelected')"
          :aria-label="t('accounts.accountOptionsAria')"
          aria-haspopup="menu"
          :aria-expanded="isAccountMenuOpen"
          @click="isAccountMenuOpen = !isAccountMenuOpen"
        >
          <div
            class="size-9 rounded-full flex items-center justify-center m3-label-large overflow-hidden"
            :style="{
              backgroundColor: customAvatar ? 'transparent' : getAvatarColor(displaySelectedOption).bg,
              color: getAvatarColor(displaySelectedOption).text,
            }"
          >
            <img
              v-if="customAvatar"
              :src="customAvatar"
              :alt="t('accounts.avatarAlt')"
              class="size-full object-cover"
            >
            <span v-else-if="displaySelectedOption">
              {{ getEmailInitial(displaySelectedOption) }}
            </span>
            <M3Icon
              v-else
              name="person"
              :size="16"
            />
          </div>
        </button>

        <!-- Account Popover Menu as Teleported Overlay -->
        <AccountPickerMenu
          :open="isAccountMenuOpen"
          :anchor-el="accountTriggerRef"
          :active-account="displaySelectedOption"
          :accounts="displayOptions"
          :custom-avatar="customAvatar"
          @close="isAccountMenuOpen = false"
          @switch-account="switchAccount"
          @manage-accounts="activeTab = 'accounts'; isAccountMenuOpen = false"
          @cycle-theme="cycleNextTheme"
          @upload-avatar="triggerAvatarUpload"
        />
      </div>
    </nav>

    <!-- Main Content Area -->
    <section
      class="m3-main-viewport relative flex flex-1 min-h-0 min-w-0 flex-col overflow-hidden bg-[var(--md-sys-color-surface)]"
      :class="isSettling && 'm3-launch-settle'"
      :style="isSettling ? { '--settle-index': 2, '--launch-stagger': settleStagger + 'ms', '--wails-draggable': 'drag', contain: 'layout style' } : { '--wails-draggable': 'drag', contain: 'layout style' }"
    >
      <Transition name="fade" mode="out-in">
        <!-- View: Upload Tab -->
        <div
          v-if="activeTab === 'upload'"
          key="upload"
          data-tab="upload"
          class="m3-tab-pane flex h-full w-full flex-1 flex-col overflow-y-auto overflow-x-hidden p-6"
          style="--wails-draggable: none"
        >
          <div
            class="w-full mx-auto flex flex-col h-full"
            :class="(uploadState.isUploading || (mockState.enabled && mockState.currentView === 'uploading'))
              ? 'max-w-[1600px]'
              : ((mockState.enabled && mockState.currentView === 'results') || (!mockState.enabled && (uploadState.uploadedFiles > 0 || uploadState.results.fail.length > 0)))
                ? 'max-w-4xl min-[1400px]:max-w-5xl'
                : 'max-w-[1120px]'"
          >
          <!-- 1. Indexing Loading Screen (When scanner is running before upload starts) -->
          <div
            v-if="uploadState.scanProgress.isScanning || (mockState.enabled && mockState.currentView === 'indexing')"
            class="h-full w-full flex flex-col items-center justify-center my-auto py-10 px-4"
            style="--wails-draggable: none"
          >
            <div class="w-full max-w-md rounded-[var(--md-sys-shape-corner-extra-large-increased)] bg-[var(--md-sys-color-surface-container)] p-8 sm:p-10 text-center shadow-xl flex flex-col items-center justify-center gap-4">
              <!-- M3E Shape-Morphing Loading Indicator -->
              <div class="flex items-center justify-center p-3 rounded-full bg-[var(--md-sys-color-primary-container)]/30">
                <M3LoadingIndicator
                  size="xl"
                  class="text-[var(--md-sys-color-primary)]"
                />
              </div>

              <div class="flex flex-col items-center gap-1.5 mt-1">
                <h2 class="m3-headline-small text-[var(--md-sys-color-on-surface)]">
                  {{ uploadState.scanProgress.phase === 'preparing' ? t('backup.preparingTitle') : t('backup.indexingTitle') }}
                </h2>
                <div class="flex items-center gap-2 mt-1">
                  <span class="rounded-full bg-[var(--md-sys-color-primary-container)] px-3 py-0.5 m3-label-large text-[var(--md-sys-color-on-primary-container)] tabular-nums">
                    {{ t('backup.filesFound', { count: uploadState.scanProgress.filesFound }) }}
                  </span>
                </div>
                <p
                  v-if="uploadState.scanProgress.currentDirectory"
                  class="m3-mono m3-body-medium mt-2 max-w-sm truncate"
                  :title="uploadState.scanProgress.currentDirectory"
                >
                  {{ uploadState.scanProgress.currentDirectory }}
                </p>
                <p
                  v-else
                  class="m3-body-medium mt-2"
                >
                  {{ uploadState.scanProgress.phase === 'preparing' ? t('backup.preparingFiles') : t('backup.scanningFolders') }}
                </p>
              </div>

              <!-- M3E Indeterminate Wavy Progress -->
              <div class="w-full max-w-xs mt-2">
                <M3WavyProgress :indeterminate="true" />
              </div>

              <div class="mt-4">
                <M3Button
                  variant="outlined"
                  size="s"
                  icon="close"
                  @click="handleCancelIndexing"
                >
                  {{ t('backup.cancelIndexing') }}
                </M3Button>
              </div>
            </div>
          </div>

          <!-- 2. If actively uploading, show Upload.vue directly in main area -->
          <div
            v-else-if="uploadState.isUploading || (mockState.enabled && mockState.currentView === 'uploading')"
            class="h-full w-full"
            style="--wails-draggable: none"
          >
            <Upload
              :is-dragging-files="isDraggingFiles && !isUploadBlocked"
              @open-sign-in="isAccountSetupOpen = true"
              @account-removed="refreshCredentials"
              @pick-more="handlePickFiles"
            />
          </div>

          <!-- 2. Results State (Upload summary matching screen-upload-results) -->
          <div
            v-else-if="(mockState.enabled && mockState.currentView === 'results') || (!mockState.enabled && (uploadState.uploadedFiles > 0 || uploadState.results.fail.length > 0))"
            class="h-full w-full flex flex-col justify-center my-auto py-6"
            style="--wails-draggable: none"
          >
            <!-- Safety Circuit Breaker Alert Banner -->
            <CircuitBreakerAlert
              @open-sign-in="isAccountSetupOpen = true"
              @account-removed="refreshCredentials"
            />

            <UploadResultsCard
              :results="uploadState.results"
              :is-dry-run="uploadState.isDryRun"
              style="--wails-draggable: none"
              @copy="handleCopyClick"
              @clear="handleResetToEmpty"
              @retry-all="handleRetryAll"
              @retry-item="handleRetryItem"
              @start-upload="handleStartRealUpload"
            />
          </div>

          <!-- 3. No account connected empty state -->
          <div
            v-else-if="(mockState.enabled && mockState.currentView === 'empty') || displayOptions.length === 0"
            class="flex h-full w-full flex-1 flex-col items-center justify-center text-center p-8 select-none my-auto"
            style="--wails-draggable: none"
          >
            <div class="m3-shape-cookie relative mb-6 flex size-28 items-center justify-center bg-[var(--md-sys-color-primary-container)] text-[var(--md-sys-color-on-primary-container)] shadow-sm">
              <M3Icon
                name="person_add"
                :filled="true"
                :size="56"
                class="text-[var(--md-sys-color-on-primary-container)]"
              />
            </div>
            <h1 class="m3-headline-large text-[var(--md-sys-color-on-surface)] select-none">
              {{ t('backup.emptyAccountTitle') }}
            </h1>
            <p class="mt-3 m3-body-medium select-none max-w-md">
              {{ t('backup.emptyAccountSubtitle') }}
            </p>
            <div class="mt-6 flex flex-wrap items-center justify-center gap-2">
              <span class="rounded-full bg-[var(--md-sys-color-surface-container-high)] px-3.5 py-1 m3-label-large text-[var(--md-sys-color-on-surface-variant)] select-none">
                {{ t('backup.featureFastBackup') }}
              </span>
              <span class="rounded-full bg-[var(--md-sys-color-surface-container-high)] px-3.5 py-1 m3-label-large text-[var(--md-sys-color-on-surface-variant)] select-none">
                {{ t('backup.featureAlbumOrg') }}
              </span>
              <span class="rounded-full bg-[var(--md-sys-color-surface-container-high)] px-3.5 py-1 m3-label-large text-[var(--md-sys-color-on-surface-variant)] select-none">
                {{ t('backup.featureQualityModes') }}
              </span>
            </div>
            <M3Button
              variant="filled"
              size="l"
              icon="person_add"
              class="mt-8"
              :aria-label="t('backup.addGoogleAccount')"
              @click="openAccountSetup"
            >
              <span>{{ t('backup.addGoogleAccount') }}</span>
            </M3Button>
            <p class="mt-4 m3-body-medium opacity-60 select-none">
              {{ t('backup.featureCredentialsNotice') }}
            </p>
          </div>

          <!-- 4. Empty State: Normal Drop View (with account connected, matching screen-upload-empty) -->
          <div
            v-else
            class="flex flex-col justify-center my-auto w-full select-none"
            style="--wails-draggable: none"
          >
            <!-- Page Header above the card -->
            <div class="mb-6 text-left w-full">
              <h1 class="m3-headline-large text-[var(--md-sys-color-on-surface)]">
                {{ t('backup.title') }}
              </h1>
              <p class="m3-body-medium mt-1">
                {{ t('backup.subtitle') }}
              </p>
            </div>

            <!-- Safety Circuit Breaker Alert Banner -->
            <CircuitBreakerAlert
              @open-sign-in="isAccountSetupOpen = true"
              @account-removed="refreshCredentials"
            />

            <!-- Token binding alert banner if needed -->
            <div
              v-if="tokenBindingEmail"
              class="w-full shrink-0 rounded-[var(--md-sys-shape-corner-large-increased)] bg-amber-500/12 p-4 mb-4 flex items-center justify-between gap-4"
              style="--wails-draggable: none"
            >
              <p class="m3-body-medium text-amber-200">
                {{ t('backup.tokenBindingAlert') }}
              </p>
              <M3Button
                variant="filled"
                size="xs"
                color="secondary"
                :disabled="isExtractingTokenBinding"
                @click="addTokenBindingAliasFromADB"
              >
                {{ isExtractingTokenBinding ? t('backup.readingAdb') : t('backup.readFromAdb') }}
              </M3Button>
            </div>

            <!-- Adaptive Two-Pane Layout (>= 840px: Primary Drop Zone + Supporting Readiness Panel) -->
            <div class="flex flex-col min-[840px]:grid min-[840px]:grid-cols-[minmax(0,1fr)_340px] gap-6 min-[840px]:items-start w-full">
              <!-- Primary Pane: Big M3 Expressive Drop Card -->
              <div
                ref="dropZoneRef"
                data-file-drop-target
                data-drop-zone="regular"
                class="drop-zone m3-drop-zone-glow group relative flex w-full min-h-[340px] flex-col items-center justify-center p-8 sm:p-10 text-center shadow-lg cursor-default select-none"
                :class="[
                  isUploadBlocked
                    ? 'is-disabled opacity-50 pointer-events-none border-[var(--md-sys-color-outline-variant)] bg-[var(--md-sys-color-surface-container)]'
                    : isDraggingFiles
                      ? 'is-dragging border-[var(--md-sys-color-primary)] bg-[var(--md-sys-color-primary-container)] text-[var(--md-sys-color-on-primary-container)] shadow-2xl ring-4 ring-[var(--md-sys-color-primary)]/20'
                      : 'border-[var(--md-sys-color-outline)] bg-[var(--md-sys-color-surface-container)] hover:border-[var(--md-sys-color-primary)]/70',
                ]"
                style="--wails-draggable: none"
                @dragenter.prevent="onDropZoneDragEnter"
                @dragover.prevent="onDropZoneDragOver"
                @dragleave.prevent="onDropZoneDragLeave"
                @drop.prevent="onDropZoneDrop"
                @click="clearDragState"
              >
                <!-- Persistent M3E Morphing Icon Tile (80x80: 24px resting -> 40px exact circle on drag-over) -->
                <div
                  class="m3-drop-zone-icon pointer-events-none flex size-20 items-center justify-center mb-5"
                  :class="
                    isDraggingFiles
                      ? 'is-dragging bg-[var(--md-sys-color-primary)] text-[var(--md-sys-color-on-primary)] shadow-lg'
                      : 'bg-[var(--md-sys-color-surface-container-highest)] text-[var(--md-sys-color-primary)] group-hover:bg-[var(--md-sys-color-primary-container)] group-hover:text-[var(--md-sys-color-on-primary-container)]'
                  "
                >
                  <M3Icon
                    :name="isDraggingFiles ? 'arrow_downward' : 'add_photo_alternate'"
                    :filled="isDraggingFiles"
                    :size="isDraggingFiles ? 40 : 36"
                  />
                </div>

                <!-- Headline & Supporting Copy -->
                <h2
                  class="m3-headline-small pointer-events-none select-none"
                  :class="isDraggingFiles ? 'text-[var(--md-sys-color-on-primary-container)]' : 'text-[var(--md-sys-color-on-surface)]'"
                >
                  {{ isDraggingFiles ? t('backup.dropFiles') : t('dropzone.readyToBackup') }}
                </h2>

                <p
                  class="m3-body-medium pointer-events-none mt-1.5 max-w-[384px] select-none"
                  :class="isDraggingFiles ? '!text-[var(--md-sys-color-on-primary-container)]/85' : ''"
                >
                  {{ isDraggingFiles ? t('backup.releaseFiles') : t('backup.dragPrompt') }}
                </p>

                <!-- Action buttons (collapsed & hidden smoothly while dragging over so icon + text center vertically) -->
                <div
                  class="m3-drop-zone-actions flex flex-col items-center gap-3 overflow-hidden z-10"
                  :class="
                    isDraggingFiles
                      ? 'max-h-0 pt-0 pb-0 px-3 opacity-0 scale-95 pointer-events-none'
                      : 'max-h-40 pt-6 pb-1 px-3 opacity-100 scale-100'
                  "
                  style="--wails-draggable: none"
                >
                  <!-- Connected button group (segmented) for Choose from Files / Choose folder -->
                  <M3ButtonGroup :connected="true">
                    <M3Button
                      variant="filled"
                      size="m"
                      icon="add"
                      :disabled="isPickingMedia || isUploadBlocked"
                      @click="handlePickFiles"
                    >
                      <span>{{ t('backup.chooseFromFiles') }}</span>
                    </M3Button>

                    <M3Button
                      variant="tonal"
                      size="m"
                      icon="folder"
                      :disabled="isPickingMedia || isUploadBlocked"
                      @click="handlePickFolder"
                    >
                      <span>{{ t('backup.chooseFolder') }}</span>
                    </M3Button>
                  </M3ButtonGroup>

                  <!-- Album Option Button -->
                  <M3Button
                    variant="tonal"
                    size="s"
                    icon="folder_special"
                    :disabled="isUploadBlocked"
                    :title="t('backup.albumButtonTitle')"
                    @click="openAlbumPrompt"
                  >
                    <span>{{ t('backup.albumPrefix', { name: albumDisplayLabel }) }}</span>
                  </M3Button>
                </div>
              </div>

              <!-- Supporting Pane: Readiness & Active Session Summary -->
              <aside class="flex flex-col gap-4 rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container)] p-5 select-none">
                <!-- Active Account Header with Expressive Cookie Badge -->
                <div class="flex items-center gap-3.5 min-w-0">
                  <div class="m3-shape-cookie flex size-12 shrink-0 items-center justify-center bg-[var(--md-sys-color-primary-container)] text-[var(--md-sys-color-on-primary-container)]">
                    <M3Icon
                      name="cloud_done"
                      :filled="true"
                      :size="24"
                    />
                  </div>
                  <div class="flex flex-col min-w-0">
                    <span class="m3-label-small text-[var(--md-sys-color-primary)]">
                      {{ t('accounts.activeAccount') }}
                    </span>
                    <span class="m3-title-medium text-[var(--md-sys-color-on-surface)] truncate">
                      {{ displaySelectedOption ? displayNameFromEmail(displaySelectedOption) : t('backup.noAccountSelected') }}
                    </span>
                    <span
                      v-if="displaySelectedOption"
                      class="m3-body-medium truncate"
                    >
                      {{ displaySelectedOption }}
                    </span>
                  </div>
                </div>

                <!-- Nested Tonal Status Tiles (outer 28px - 20px padding -> 12px inner) -->
                <div class="flex flex-col gap-2.5">
                  <div class="flex items-center justify-between gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container-high)] px-3.5 py-3">
                    <span class="m3-body-medium">{{ t('backup.featureQualityModes') }}</span>
                    <span
                      class="m3-surface-transition rounded-full px-2.5 py-0.5 m3-label-small inline-flex items-center shrink-0"
                      :class="
                        preferencesState.useQuota
                          ? 'bg-[var(--md-sys-color-error-container)] text-[var(--md-sys-color-on-error-container)]'
                          : preferencesState.saver
                            ? 'bg-[var(--md-sys-color-tertiary-container)] text-[var(--md-sys-color-on-tertiary-container)]'
                            : 'bg-[var(--md-sys-color-primary-container)] text-[var(--md-sys-color-on-primary-container)]'
                      "
                    >
                      {{ qualityModeLabel }}
                    </span>
                  </div>

                  <button
                    type="button"
                    class="m3-surface-transition flex w-full items-center justify-between gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container-high)] px-3.5 py-3 text-left hover:bg-[var(--md-sys-color-surface-container-highest)] cursor-pointer"
                    :disabled="isUploadBlocked"
                    :title="t('backup.albumButtonTitle')"
                    @click="openAlbumPrompt"
                  >
                    <span class="m3-body-medium shrink-0">{{ t('backup.featureAlbumOrg') }}</span>
                    <span class="m3-label-large text-[var(--md-sys-color-on-surface)] truncate">
                      {{ albumDisplayLabel }}
                    </span>
                  </button>

                  <div class="flex items-center justify-between gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container-high)] px-3.5 py-3">
                    <span class="m3-body-medium">{{ t('activity.processedThisSession') }}</span>
                    <span class="m3-label-large tabular-nums text-[var(--md-sys-color-on-surface)]">
                      {{ t('activity.filesCount', { count: displayProcessedCount }) }}
                    </span>
                  </div>
                </div>

                <!-- Local Credentials Footnote -->
                <div class="flex items-center gap-2 px-1 m3-body-medium">
                  <M3Icon name="verified_user" :size="16" class="shrink-0 text-[var(--md-sys-color-primary)]" />
                  <span>{{ t('backup.credentialsStay') }}</span>
                </div>
              </aside>
            </div>
          </div>
        </div>
      </div>

        <!-- View: Folders Tab -->
        <div
          v-else-if="activeTab === 'folders'"
          key="folders"
          data-tab="folders"
          class="m3-tab-pane flex h-full w-full flex-1 flex-col overflow-y-auto overflow-x-hidden p-6"
          style="--wails-draggable: none"
        >
          <FoldersView
            :key="selectedOption + '-' + options.join(',')"
            @upload-folder="onUploadFolderFromSettings"
          />
        </div>

        <!-- View: Activity Tab (Task 2: 2-column grid on >=1100px; Task 8: no live logs for normal users) -->
        <div
          v-else-if="activeTab === 'activity'"
          key="activity"
          data-tab="activity"
          class="m3-tab-pane flex h-full w-full flex-1 flex-col overflow-y-auto overflow-x-hidden p-6"
          style="--wails-draggable: none"
        >
          <div class="w-full max-w-[1400px] mx-auto flex flex-col gap-6 pb-12">
            <!-- Header -->
            <div class="flex flex-col gap-1">
              <h1 class="m3-headline-large text-[var(--md-sys-color-on-surface)]">
                {{ t('activity.title') }}
              </h1>
              <p class="m3-body-medium">
                {{ t('activity.subtitle') }}
              </p>
            </div>

            <!-- 2-column grid on >=1100px -->
            <div class="grid grid-cols-1 min-[1100px]:grid-cols-2 gap-6 items-start">
              <!-- Column 1: Health status, counters, problems -->
              <div class="flex flex-col gap-6">
                <!-- Health Status Banner (Task 11: plain language) -->
                <div
                  class="flex items-center justify-between gap-4 rounded-[var(--md-sys-shape-corner-extra-large)] p-5"
                  :class="logProblemCount > 0
                    ? 'bg-[var(--md-sys-color-error-container)]/35 text-[var(--md-sys-color-on-surface)]'
                    : 'bg-[var(--md-sys-color-success-container)]/35 text-[var(--md-sys-color-on-surface)]'"
                >
                  <div class="flex items-center gap-3.5 min-w-0">
                    <div
                      class="flex size-11 shrink-0 items-center justify-center rounded-[var(--md-sys-shape-corner-medium)]"
                      :class="logProblemCount > 0
                        ? 'bg-[var(--md-sys-color-error)] text-[var(--md-sys-color-on-error)]'
                        : 'bg-[var(--md-sys-color-success)] text-[var(--md-sys-color-on-success)]'"
                    >
                      <M3Icon
                        :name="logProblemCount > 0 ? 'warning' : 'check_circle'"
                        :size="24"
                      />
                    </div>
                    <div class="flex flex-col min-w-0">
                      <span class="m3-title-medium">
                        {{ logProblemCount > 0 ? (logProblemCount === 1 ? t('activity.oneProblemFound') : t('activity.problemsFound', { count: logProblemCount })) : t('activity.noProblemsFound') }}
                      </span>
                      <span class="m3-body-medium">
                        {{ logProblemCount > 0 ? t('activity.reviewIssues') : t('activity.allRunning') }}
                      </span>
                    </div>
                  </div>
                </div>

                <!-- Session Counters -->
                <div class="grid grid-cols-1 sm:grid-cols-2 gap-4">
                  <div class="flex flex-col gap-2 rounded-[var(--md-sys-shape-corner-large-increased)] bg-[var(--md-sys-color-surface-container)] p-5">
                    <div class="flex items-center gap-2 text-[var(--md-sys-color-primary)]">
                      <M3Icon name="history" :size="20" />
                      <span class="m3-title-medium text-[var(--md-sys-color-on-surface)]">{{ t('activity.backupSession') }}</span>
                    </div>
                    <p class="m3-body-medium leading-relaxed">
                      {{ t('activity.backupSessionDesc') }}
                    </p>
                    <div class="mt-2 flex items-center justify-between m3-body-medium border-t border-[var(--md-sys-color-outline-variant)]/30 pt-3">
                      <span>{{ t('activity.processedThisSession') }}</span>
                      <span class="m3-label-large tabular-nums text-[var(--md-sys-color-on-surface)]">{{ t('activity.filesCount', { count: displayProcessedCount }) }}</span>
                    </div>
                  </div>

                  <div class="flex flex-col gap-2 rounded-[var(--md-sys-shape-corner-large-increased)] bg-[var(--md-sys-color-surface-container)] p-5">
                    <div class="flex items-center gap-2 text-[var(--md-sys-color-primary)]">
                      <M3Icon name="fingerprint" :size="20" />
                      <span class="m3-title-medium text-[var(--md-sys-color-on-surface)]">{{ t('activity.dedupCache') }}</span>
                    </div>
                    <p class="m3-body-medium leading-relaxed">
                      {{ t('activity.dedupCacheDesc') }}
                    </p>
                    <div class="mt-2 flex items-center justify-between m3-body-medium border-t border-[var(--md-sys-color-outline-variant)]/30 pt-3">
                      <span>{{ t('activity.skippedDuplicates') }}</span>
                      <span class="m3-label-large tabular-nums text-[var(--md-sys-color-on-surface)]">{{ t('activity.filesCount', { count: displaySkippedCount }) }}</span>
                    </div>
                  </div>
                </div>

                <!-- Problems (Task 4c: Classified errors with plain-language recovery action) -->
                <div class="flex flex-col gap-3 rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container)] p-6">
                  <div class="flex items-center justify-between">
                    <div class="flex items-center gap-2 text-[var(--md-sys-color-error)]">
                      <M3Icon name="report_problem" :size="20" />
                      <h2 class="m3-headline-small text-[var(--md-sys-color-on-surface)]">
                        {{ t('activity.problems') }}
                      </h2>
                    </div>
                    <div class="flex items-center gap-2">
                      <span class="m3-body-medium">
                        {{ t('activity.problemsCount', { count: displayProblems.length }) }}
                      </span>
                      <M3Button
                        v-if="displayProblems.length > 0"
                        variant="text"
                        size="xs"
                        class="text-[var(--md-sys-color-error)]"
                        @click="clearProblems"
                      >
                        <span>{{ t('activity.clear') }}</span>
                      </M3Button>
                    </div>
                  </div>

                  <div class="flex flex-col gap-3 mt-1">
                    <div
                      v-for="prob in displayProblems"
                      :key="prob.id"
                      class="flex flex-col gap-2 rounded-[var(--md-sys-shape-corner-large)] bg-[var(--md-sys-color-surface-container-high)] p-4"
                    >
                      <div class="flex items-center justify-between gap-3">
                        <div class="flex items-center gap-2 min-w-0">
                          <span class="rounded-md bg-[var(--md-sys-color-error-container)] px-2 py-0.5 m3-label-small text-[var(--md-sys-color-on-error-container)]">
                            {{ prob.reasonCode || prob.level }}
                          </span>
                          <span class="m3-title-medium text-[var(--md-sys-color-on-surface)] truncate">
                            {{ prob.fileName || prob.category || t('activity.notice') }}
                          </span>
                        </div>
                        <span class="m3-body-medium shrink-0">
                          {{ prob.timestamp ? new Date(prob.timestamp).toLocaleTimeString() : '' }}
                        </span>
                      </div>

                      <p class="m3-body-medium text-[var(--md-sys-color-on-surface)] leading-relaxed">
                        {{ formatProblemMessage(prob) }}
                      </p>

                      <div
                        v-if="prob.suggestedAction || formatProblemAction(prob)"
                        class="flex items-start gap-2 rounded-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-surface-container-highest)] p-3 m3-body-medium"
                      >
                        <M3Icon
                          name="lightbulb"
                          :size="16"
                          class="shrink-0 text-[var(--md-sys-color-primary)] mt-0.5"
                        />
                        <div class="leading-relaxed">
                          <strong class="text-[var(--md-sys-color-on-surface)]">{{ t('activity.howToFix') }} </strong>
                          {{ formatProblemAction(prob) }}
                        </div>
                      </div>
                    </div>

                    <div
                      v-if="displayProblems.length === 0"
                      class="flex flex-col items-center justify-center gap-2.5 p-6 text-center m3-body-medium"
                    >
                      <div class="m3-shape-scallop flex size-12 items-center justify-center bg-[var(--md-sys-color-success-container)] text-[var(--md-sys-color-on-success-container)]">
                        <M3Icon name="check_circle" :filled="true" :size="24" />
                      </div>
                      <span>{{ t('activity.noProblems') }}</span>
                    </div>
                  </div>
                </div>
              </div>

              <!-- Column 2: Backup history -->
              <div class="flex flex-col gap-6">
                <!-- Backup History -->
                <div class="flex flex-col gap-3 rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container)] p-6">
                  <div class="flex items-center justify-between">
                    <div class="flex items-center gap-2 text-[var(--md-sys-color-primary)]">
                      <M3Icon name="cloud_done" :size="20" />
                      <h2 class="m3-headline-small text-[var(--md-sys-color-on-surface)]">
                        {{ t('activity.backupHistory') }}
                      </h2>
                    </div>
                    <div class="flex items-center gap-2">
                      <span class="m3-body-medium">
                        {{ t('activity.recentBatches') }}
                      </span>
                      <M3Button
                        v-if="displayBatches.length > 0"
                        variant="text"
                        size="xs"
                        @click="clearBackupHistory"
                      >
                        <span>{{ t('activity.clear') }}</span>
                      </M3Button>
                    </div>
                  </div>

                  <div class="flex flex-col gap-2.5 mt-1">
                    <div
                      v-for="batch in displayBatches"
                      :key="batch.runId"
                      class="m3-surface-transition rounded-[var(--md-sys-shape-corner-large)] bg-[var(--md-sys-color-surface-container-low)] overflow-hidden"
                    >
                      <!-- Main Clickable Batch Row -->
                      <div
                        class="m3-surface-transition flex items-center justify-between gap-4 p-4 cursor-pointer hover:bg-[var(--md-sys-color-surface-container-high)]/70"
                        @click="toggleRunExpand(batch.runId)"
                      >
                        <div class="flex items-center gap-3.5 min-w-0">
                          <div class="flex size-10 shrink-0 items-center justify-center rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-primary-container)] text-[var(--md-sys-color-on-primary-container)]">
                            <M3Icon name="backup" :size="20" />
                          </div>
                          <div class="flex flex-col min-w-0">
                            <div class="flex items-center gap-2">
                              <span class="m3-title-medium text-[var(--md-sys-color-on-surface)] truncate">
                                {{ formatBatchName(batch.name) }}
                              </span>
                              <span class="m3-body-medium">
                                {{ formatBatchTimestamp(batch.timestamp) }}
                              </span>
                            </div>
                            <span class="m3-body-medium">
                              {{ t('activity.batchSummary', { count: batch.totalCount, duration: batch.duration, size: batch.sizeFormatted }) }}
                            </span>
                          </div>
                        </div>

                        <div class="flex items-center gap-2 shrink-0">
                          <span
                            class="rounded-full px-3 py-1 m3-label-large"
                            :class="batch.failedCount > 0
                              ? 'bg-[var(--md-sys-color-error-container)] text-[var(--md-sys-color-on-error-container)]'
                              : 'bg-[var(--md-sys-color-success-container)] text-[var(--md-sys-color-on-success-container)]'"
                          >
                            {{ batch.failedCount > 0 ? t('activity.failedCount', { count: batch.failedCount }) : t('activity.allCompleted') }}
                          </span>
                          <M3Icon
                            name="expand_more"
                            :size="20"
                            class="m3-expand-chevron text-[var(--md-sys-color-on-surface-variant)]"
                            :class="selectedRunId === batch.runId ? 'rotate-180' : ''"
                          />
                        </div>
                      </div>

                      <!-- Expandable Files in Run with M3E spring transition -->
                      <div
                        class="m3-expand-collapse grid"
                        :class="selectedRunId === batch.runId ? 'grid-rows-[1fr] opacity-100' : 'grid-rows-[0fr] opacity-0 pointer-events-none'"
                      >
                        <div class="overflow-hidden">
                          <div class="flex flex-col border-t border-[var(--md-sys-color-outline-variant)]/20 bg-[var(--md-sys-color-surface-container)]/60 p-3.5 sm:p-4 gap-2">
                            <div class="flex items-center justify-between px-1 m3-label-small text-[var(--md-sys-color-on-surface-variant)]">
                              <span>{{ t('activity.filesInRun', { count: getRunFiles(batch.runId).length }) }}</span>
                              <span v-if="batch.uploadedCount > 0">{{ t('activity.uploadedCount', { count: batch.uploadedCount }) }}</span>
                            </div>

                            <div
                              v-if="getRunFiles(batch.runId).length === 0"
                              class="py-4 text-center m3-body-medium"
                            >
                              {{ t('activity.noFileLogs') }}
                            </div>

                            <div v-else class="flex flex-col gap-1.5 max-h-56 overflow-y-auto pr-1">
                              <div
                                v-for="file in getRunFiles(batch.runId)"
                                :key="file.id"
                                class="flex items-center justify-between gap-3 rounded-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-surface-container-high)] px-3 py-2"
                              >
                                <div class="flex items-center gap-2.5 min-w-0 flex-1">
                                  <M3Icon
                                    :name="file.outcome === 'FAILED' ? 'error' : file.outcome?.startsWith('SKIPPED') ? 'skip_next' : 'check_circle'"
                                    :size="16"
                                    :class="file.outcome === 'FAILED' ? 'text-[var(--md-sys-color-error)]' : file.outcome?.startsWith('SKIPPED') ? 'text-[var(--md-sys-color-on-surface-variant)]' : 'text-[var(--md-sys-color-primary)]'"
                                  />
                                  <span class="truncate m3-mono m3-body-medium text-[var(--md-sys-color-on-surface)]" :title="file.filePath || file.fileName">
                                    {{ file.fileName || file.filePath }}
                                  </span>
                                </div>

                                <div class="flex items-center gap-2 shrink-0">
                                  <span v-if="file.sizeBytes" class="m3-body-medium">
                                    {{ formatFileSize(file.sizeBytes) }}
                                  </span>
                                  <span
                                    class="rounded-full px-2 py-0.5 m3-label-small"
                                    :class="file.outcome === 'FAILED'
                                      ? 'bg-[var(--md-sys-color-error-container)] text-[var(--md-sys-color-on-error-container)]'
                                      : file.outcome?.startsWith('SKIPPED')
                                        ? 'bg-[var(--md-sys-color-surface-container-highest)] text-[var(--md-sys-color-on-surface-variant)]'
                                        : 'bg-[var(--md-sys-color-primary-container)] text-[var(--md-sys-color-on-primary-container)]'"
                                  >
                                    {{ file.outcome === 'UPLOADED' ? t('upload.completed') : file.outcome?.startsWith('SKIPPED') ? t('thread.skipped') : t('upload.failed') }}
                                  </span>
                                </div>
                              </div>
                            </div>
                          </div>
                        </div>
                      </div>
                    </div>

                    <div
                      v-if="displayBatches.length === 0"
                      class="flex flex-col items-center justify-center gap-2.5 p-6 text-center m3-body-medium"
                    >
                      <div class="m3-shape-scallop flex size-12 items-center justify-center bg-[var(--md-sys-color-surface-container-high)] text-[var(--md-sys-color-on-surface-variant)]">
                        <M3Icon name="cloud_done" :size="22" />
                      </div>
                      <span>{{ t('activity.noRecentBatches') }}</span>
                    </div>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>

        <!-- View: Accounts Tab (Task 2: 2-column grid on >=1100px) -->
        <div
          v-else-if="activeTab === 'accounts'"
          key="accounts"
          data-tab="accounts"
          class="m3-tab-pane flex h-full w-full flex-1 flex-col overflow-y-auto overflow-x-hidden p-6"
          style="--wails-draggable: none"
        >
          <div class="w-full max-w-[1400px] mx-auto flex flex-col gap-6">
            <!-- Header (Task 11: plain language) -->
            <div class="flex flex-col sm:flex-row sm:items-center justify-between gap-4">
              <div class="flex flex-col gap-1">
                <h1 class="m3-headline-large text-[var(--md-sys-color-on-surface)]">
                  {{ t('accounts.title') }}
                </h1>
                <p class="m3-body-medium">
                  {{ t('accounts.subtitle') }}
                </p>
              </div>

              <M3Button
                variant="filled"
                size="m"
                icon="person_add"
                @click="openAccountSetup"
              >
                <span>{{ t('accounts.addAccount') }}</span>
              </M3Button>
            </div>

            <!-- Safety Circuit Breaker Alert Banner -->
            <CircuitBreakerAlert
              @open-sign-in="isAccountSetupOpen = true"
              @account-removed="refreshCredentials"
            />

            <!-- 2-column grid on >=1100px -->
            <div class="grid grid-cols-1 min-[1100px]:grid-cols-2 gap-6 items-start">
              <!-- Left Column: Active Account Card -->
              <div
                v-if="displaySelectedOption"
                class="flex flex-col gap-4 rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container)] p-6"
              >
                <div class="flex items-center justify-between border-b border-[var(--md-sys-color-outline-variant)]/30 pb-3">
                  <span class="m3-label-small text-[var(--md-sys-color-primary)]">
                    {{ t('accounts.activeAccount') }}
                  </span>
                  <span class="rounded-full bg-[var(--md-sys-color-primary-container)] px-2.5 py-0.5 m3-label-small text-[var(--md-sys-color-on-primary-container)]">
                    {{ t('accounts.selected') }}
                  </span>
                </div>

                <div class="flex flex-col sm:flex-row sm:items-center justify-between gap-4">
                  <div class="flex items-center gap-4 min-w-0">
                    <div
                      class="m3-avatar-trigger group/avatar relative size-16 shrink-0 cursor-pointer overflow-hidden rounded-[var(--md-sys-shape-corner-large)] shadow-inner hover:scale-105"
                      :style="{
                        backgroundColor: customAvatar ? 'transparent' : getAvatarColor(displaySelectedOption).bg,
                        color: getAvatarColor(displaySelectedOption).text,
                      }"
                      :title="t('accounts.changePhotoTitle')"
                      role="button"
                      tabindex="0"
                      @click="triggerAvatarUpload"
                      @keydown.enter="triggerAvatarUpload"
                    >
                      <img
                        v-if="customAvatar"
                        :src="customAvatar"
                        :alt="t('accounts.avatarAlt')"
                        class="size-full object-cover"
                      >
                      <span
                        v-else
                        class="flex size-full items-center justify-center m3-headline-small"
                      >
                        {{ getEmailInitial(displaySelectedOption) }}
                      </span>
                      <div class="m3-avatar-overlay absolute inset-0 flex items-center justify-center bg-black/60 opacity-0 group-hover/avatar:opacity-100">
                        <M3Icon
                          name="photo_camera"
                          :size="18"
                          class="text-white"
                        />
                      </div>
                    </div>

                    <div class="flex flex-col min-w-0">
                      <div class="flex items-center gap-2">
                        <h2 class="truncate m3-headline-small text-[var(--md-sys-color-on-surface)]">
                          {{ displayNameFromEmail(displaySelectedOption) }}
                        </h2>
                      </div>
                      <span class="truncate m3-body-medium">
                        {{ displaySelectedOption }}
                      </span>
                    </div>
                  </div>

                  <div class="flex items-center gap-2">
                    <M3Button
                      variant="tonal"
                      size="s"
                      icon="photo_camera"
                      @click="triggerAvatarUpload"
                    >
                      <span>{{ t('accounts.changePhoto') }}</span>
                    </M3Button>
                    <M3Button
                      variant="tonal"
                      size="s"
                      icon="edit"
                      @click="openEditNameDialog"
                    >
                      <span>{{ t('accounts.editName') }}</span>
                    </M3Button>
                  </div>
                </div>
              </div>

              <!-- Prompt if no account active -->
              <div
                v-else
                class="flex flex-col items-center justify-center gap-2 p-8 text-center rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container)]"
              >
                <div class="m3-shape-cookie mb-1 flex size-16 items-center justify-center bg-[var(--md-sys-color-surface-container-high)] text-[var(--md-sys-color-on-surface-variant)]">
                  <M3Icon name="no_accounts" :size="32" />
                </div>
                <p class="m3-title-medium text-[var(--md-sys-color-on-surface)]">{{ t('accounts.noAccountSelected') }}</p>
                <p class="m3-body-medium">{{ t('accounts.signInPrompt') }}</p>
              </div>

              <!-- Right Column: Connected Accounts List -->
              <div class="flex flex-col gap-3 rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container)] p-6">
                <h2 class="m3-headline-small text-[var(--md-sys-color-on-surface)]">
                  {{ t('accounts.connectedAccounts') }} ({{ displayOptions.length }})
                </h2>

                <div
                  v-if="displayOptions.length === 0"
                  class="flex flex-col items-center justify-center gap-2 p-8 text-center m3-body-medium"
                >
                  <div class="m3-shape-cookie mb-1 flex size-16 items-center justify-center bg-[var(--md-sys-color-surface-container-high)] text-[var(--md-sys-color-on-surface-variant)]">
                    <M3Icon name="no_accounts" :size="32" />
                  </div>
                  <p>{{ t('accounts.noAccountsYet') }}</p>
                  <M3Button
                    variant="filled"
                    size="s"
                    icon="person_add"
                    class="mt-4"
                    @click="openAccountSetup"
                  >
                    <span>{{ t('accounts.addFirstAccount') }}</span>
                  </M3Button>
                </div>

                <div
                  v-else
                  class="flex flex-col divide-y divide-[var(--md-sys-color-outline-variant)]/20"
                >
                  <div
                    v-for="opt in displayOptions"
                    :key="opt"
                    class="flex items-center justify-between py-3.5 first:pt-1 last:pb-1"
                  >
                    <div class="flex items-center gap-3.5 min-w-0">
                      <div
                        class="size-10 shrink-0 rounded-2xl flex items-center justify-center m3-title-medium overflow-hidden"
                        :style="{
                          backgroundColor: getAvatarColor(opt).bg,
                          color: getAvatarColor(opt).text,
                        }"
                      >
                        <img
                          v-if="getCustomAvatar(opt)"
                          :src="getCustomAvatar(opt)!"
                          :alt="opt"
                          class="size-full object-cover"
                        />
                        <span v-else>
                          {{ getEmailInitial(opt) }}
                        </span>
                      </div>
                      <div class="flex flex-col min-w-0">
                        <div class="flex items-center gap-2">
                          <span class="truncate m3-title-medium text-[var(--md-sys-color-on-surface)]">
                            {{ displayNameFromEmail(opt) }}
                          </span>
                          <span
                            v-if="opt === displaySelectedOption"
                            class="rounded-full bg-[var(--md-sys-color-primary-container)] px-2 py-0.5 m3-label-small text-[var(--md-sys-color-on-primary-container)]"
                          >
                            {{ t('accounts.active') }}
                          </span>
                        </div>
                        <span class="truncate m3-body-medium">
                          {{ opt }}
                        </span>
                      </div>
                    </div>

                    <div class="flex items-center gap-2">
                      <M3Button
                        v-if="opt !== displaySelectedOption"
                        variant="tonal"
                        size="xs"
                        icon="swap_horiz"
                        @click="displaySelectedOption = opt"
                      >
                        <span>{{ t('accounts.switch') }}</span>
                      </M3Button>
                      <M3Button
                        variant="tonal"
                        destructive
                        size="xs"
                        icon="delete"
                        :loading="removingAccount === opt"
                        @click="promptRemoveAccount(opt)"
                      >
                        <span>{{ t('accounts.remove') }}</span>
                      </M3Button>
                    </div>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>

        <!-- View: Settings Tab (Task 2 & 10: wide screen max-w-[1700px]) -->
        <div
          v-else-if="activeTab === 'settings'"
          key="settings"
          data-tab="settings"
          class="m3-tab-pane flex h-full w-full flex-1 flex-col overflow-y-auto overflow-x-hidden p-6"
          style="--wails-draggable: none"
        >
          <div class="w-full max-w-[1700px] mx-auto flex flex-col">
            <TooltipProvider disable-hoverable-content>
              <SettingsPanel
                @upload-folder="onUploadFolderFromSettings"
                @navigate-tab="(tab) => activeTab = tab"
              />
            </TooltipProvider>
          </div>
        </div>

        <!-- View: About Tab -->
        <div
          v-else-if="activeTab === 'about'"
          key="about"
          data-tab="about"
          class="m3-tab-pane flex h-full w-full flex-1 flex-col overflow-y-auto overflow-x-hidden p-6"
          style="--wails-draggable: none"
        >
          <div class="w-full max-w-[768px] mx-auto flex flex-col">
            <AboutView />
          </div>
        </div>

        <!-- View: Developer Tab (Task 8: only visible when unlocked) -->
        <div
          v-else-if="activeTab === 'developer' && devOptionsState.unlocked"
          key="developer"
          data-tab="developer"
          class="m3-tab-pane flex h-full w-full flex-1 flex-col overflow-y-auto overflow-x-hidden p-6"
          style="--wails-draggable: none"
        >
          <div class="w-full max-w-[1600px] mx-auto flex flex-col">
            <DeveloperView :live-logs="activityLogs" @clear-logs="clearBackupHistory" />
          </div>
        </div>
      </Transition>
    </section>

    <!-- Bottom Navigation Bar (M3 Expressive Style, visible at compact width < 600px) -->
    <nav
      class="flex min-[600px]:hidden h-16 w-full shrink-0 items-center justify-around bg-[var(--md-sys-color-surface-container)] px-1 select-none z-20"
      style="--wails-draggable: none"
      :aria-label="t('nav.ariaLabel')"
    >
      <button
        type="button"
        data-nav-tab="upload"
        class="m3-nav-rail-btn group relative flex flex-1 min-w-[48px] min-h-[48px] h-full flex-col items-center justify-center gap-0.5 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--md-sys-color-primary)] rounded-[var(--md-sys-shape-corner-medium)]"
        :title="t('nav.backup')"
        :aria-label="t('nav.backup')"
        :aria-current="activeTab === 'upload' ? 'page' : undefined"
        @click="activeTab = 'upload'"
      >
        <div
          class="m3-nav-pill flex items-center justify-center w-14 h-8 rounded-full"
          :class="activeTab === 'upload'
            ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
            : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)]/60 group-hover:text-[var(--md-sys-color-on-surface)]'"
        >
          <M3Icon name="cloud_upload" :filled="activeTab === 'upload'" :size="22" />
        </div>
        <span
          class="m3-rail-label truncate max-w-full px-1"
          :class="activeTab === 'upload' ? 'font-bold text-[var(--md-sys-color-on-surface)]' : 'text-[var(--md-sys-color-on-surface-variant)]'"
        >
          {{ t('nav.backup') }}
        </span>
      </button>

      <button
        type="button"
        data-nav-tab="folders"
        class="m3-nav-rail-btn group relative flex flex-1 min-w-[48px] min-h-[48px] h-full flex-col items-center justify-center gap-0.5 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--md-sys-color-primary)] rounded-[var(--md-sys-shape-corner-medium)]"
        :title="t('nav.folders')"
        :aria-label="t('nav.folders')"
        :aria-current="activeTab === 'folders' ? 'page' : undefined"
        @click="activeTab = 'folders'"
      >
        <div
          class="m3-nav-pill flex items-center justify-center w-14 h-8 rounded-full"
          :class="activeTab === 'folders'
            ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
            : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)]/60 group-hover:text-[var(--md-sys-color-on-surface)]'"
        >
          <M3Icon name="folder" :filled="activeTab === 'folders'" :size="22" />
        </div>
        <span
          class="m3-rail-label truncate max-w-full px-1"
          :class="activeTab === 'folders' ? 'font-bold text-[var(--md-sys-color-on-surface)]' : 'text-[var(--md-sys-color-on-surface-variant)]'"
        >
          {{ t('nav.folders') }}
        </span>
      </button>

      <button
        type="button"
        data-nav-tab="activity"
        class="m3-nav-rail-btn group relative flex flex-1 min-w-[48px] min-h-[48px] h-full flex-col items-center justify-center gap-0.5 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--md-sys-color-primary)] rounded-[var(--md-sys-shape-corner-medium)]"
        :title="t('nav.activity')"
        :aria-label="t('nav.activity')"
        :aria-current="activeTab === 'activity' ? 'page' : undefined"
        @click="activeTab = 'activity'"
      >
        <div
          class="m3-nav-pill relative flex items-center justify-center w-14 h-8 rounded-full"
          :class="activeTab === 'activity'
            ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
            : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)]/60 group-hover:text-[var(--md-sys-color-on-surface)]'"
        >
          <M3Icon name="list_alt" :filled="activeTab === 'activity'" :size="22" />
          <span
            v-if="logProblemCount > 0"
            class="absolute -top-0.5 right-2 flex size-3.5 items-center justify-center rounded-full bg-[var(--md-sys-color-error)] m3-badge-label text-[var(--md-sys-color-on-error)]"
          >
            {{ logProblemCount > 9 ? '9+' : logProblemCount }}
          </span>
        </div>
        <span
          class="m3-rail-label truncate max-w-full px-1"
          :class="activeTab === 'activity' ? 'font-bold text-[var(--md-sys-color-on-surface)]' : 'text-[var(--md-sys-color-on-surface-variant)]'"
        >
          {{ t('nav.activity') }}
        </span>
      </button>

      <button
        type="button"
        data-nav-tab="accounts"
        class="m3-nav-rail-btn group relative flex flex-1 min-w-[48px] min-h-[48px] h-full flex-col items-center justify-center gap-0.5 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--md-sys-color-primary)] rounded-[var(--md-sys-shape-corner-medium)]"
        :title="t('nav.accounts')"
        :aria-label="t('nav.accounts')"
        :aria-current="activeTab === 'accounts' ? 'page' : undefined"
        @click="activeTab = 'accounts'"
      >
        <div
          class="m3-nav-pill flex items-center justify-center w-14 h-8 rounded-full"
          :class="activeTab === 'accounts'
            ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
            : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)]/60 group-hover:text-[var(--md-sys-color-on-surface)]'"
        >
          <M3Icon name="manage_accounts" :filled="activeTab === 'accounts'" :size="22" />
        </div>
        <span
          class="m3-rail-label truncate max-w-full px-1"
          :class="activeTab === 'accounts' ? 'font-bold text-[var(--md-sys-color-on-surface)]' : 'text-[var(--md-sys-color-on-surface-variant)]'"
        >
          {{ t('nav.accounts') }}
        </span>
      </button>

      <button
        type="button"
        data-nav-tab="settings"
        class="m3-nav-rail-btn group relative flex flex-1 min-w-[48px] min-h-[48px] h-full flex-col items-center justify-center gap-0.5 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--md-sys-color-primary)] rounded-[var(--md-sys-shape-corner-medium)]"
        :title="t('nav.settings')"
        :aria-label="t('nav.settings')"
        :aria-current="activeTab === 'settings' ? 'page' : undefined"
        @click="activeTab = 'settings'"
      >
        <div
          class="m3-nav-pill flex items-center justify-center w-14 h-8 rounded-full"
          :class="activeTab === 'settings'
            ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
            : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)]/60 group-hover:text-[var(--md-sys-color-on-surface)]'"
        >
          <M3Icon name="settings" :filled="activeTab === 'settings'" :size="22" />
        </div>
        <span
          class="m3-rail-label truncate max-w-full px-1"
          :class="activeTab === 'settings' ? 'font-bold text-[var(--md-sys-color-on-surface)]' : 'text-[var(--md-sys-color-on-surface-variant)]'"
        >
          {{ t('nav.settings') }}
        </span>
      </button>

      <button
        type="button"
        data-nav-tab="about"
        class="m3-nav-rail-btn group relative flex flex-1 min-w-[48px] min-h-[48px] h-full flex-col items-center justify-center gap-0.5 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--md-sys-color-primary)] rounded-[var(--md-sys-shape-corner-medium)]"
        :title="t('nav.about')"
        :aria-label="t('nav.about')"
        :aria-current="activeTab === 'about' ? 'page' : undefined"
        @click="activeTab = 'about'"
      >
        <div
          class="m3-nav-pill flex items-center justify-center w-14 h-8 rounded-full"
          :class="activeTab === 'about'
            ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
            : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)]/60 group-hover:text-[var(--md-sys-color-on-surface)]'"
        >
          <M3Icon name="info" :filled="activeTab === 'about'" :size="22" />
        </div>
        <span
          class="m3-rail-label truncate max-w-full px-1"
          :class="activeTab === 'about' ? 'font-bold text-[var(--md-sys-color-on-surface)]' : 'text-[var(--md-sys-color-on-surface-variant)]'"
        >
          {{ t('nav.about') }}
        </span>
      </button>
    </nav>

    <!-- Add Account Dialog -->
    <GoogleAuthSetup
      v-model:open="isAccountSetupOpen"
      @account-added="handleAccountAdded"
    />

    <!-- Album Name Input State (M3E Modal Dialog) -->
    <Teleport to="body">
      <Transition name="m3-dialog-modal">
        <div
          v-if="showAlbumInput"
          class="m3-dialog-wrapper fixed inset-0 z-50 grid place-items-center p-4 select-none overflow-y-auto"
          style="--wails-draggable: none"
          @click.self="cancelAlbumUpload"
        >
          <div
            ref="albumDialogCardRef"
            tabindex="-1"
            class="m3-dialog-card relative flex w-full max-w-[460px] flex-col gap-5 rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container-high)] p-6 shadow-2xl outline-none focus-visible:outline-[3px] focus-visible:outline-[var(--md-sys-color-primary)]"
            role="dialog"
            aria-modal="true"
            aria-labelledby="album-dialog-title"
            aria-describedby="album-dialog-desc"
            @click.stop
          >
            <!-- M3E Centered Hero Icon + Headline -->
            <div class="flex flex-col items-center text-center gap-3">
              <div class="m3-shape-scallop flex size-14 items-center justify-center bg-[var(--md-sys-color-primary-container)] text-[var(--md-sys-color-on-primary-container)]">
                <M3Icon
                  name="folder_special"
                  :filled="true"
                  :size="28"
                />
              </div>
              <div class="flex flex-col gap-1">
                <h2
                  id="album-dialog-title"
                  class="m3-headline-small text-[var(--md-sys-color-on-surface)] select-none"
                >
                  {{ pendingFiles.length > 0 ? t('dialogs.album.titleBackup') : t('dialogs.album.titleOptions') }}
                </h2>
                <p
                  id="album-dialog-desc"
                  class="m3-body-medium text-[var(--md-sys-color-on-surface-variant)] select-none"
                >
                  {{ pendingFiles.length > 0 ? t('dialogs.album.itemsSelected', { count: pendingFileCount }) : t('dialogs.album.organizeSubtitle') }}
                </p>
              </div>
            </div>

            <!-- M3E Connected Button Group Mode Selector -->
            <div class="flex justify-center">
              <M3ButtonGroup :connected="true">
                <M3Button
                  size="s"
                  :toggle="true"
                  :selected="albumTargetMode === 'none' && !albumNameOrKey"
                  :variant="albumTargetMode === 'none' && !albumNameOrKey ? 'tonal' : 'outlined'"
                  @click="albumTargetMode = 'none'; albumNameOrKey = ''"
                >
                  {{ t('dialogs.album.none') }}
                </M3Button>
                <M3Button
                  size="s"
                  :toggle="true"
                  :selected="albumTargetMode === 'auto'"
                  :variant="albumTargetMode === 'auto' ? 'tonal' : 'outlined'"
                  @click="albumTargetMode = 'auto'; albumNameOrKey = ''"
                >
                  {{ t('dialogs.album.autoByFolder') }}
                </M3Button>
                <M3Button
                  size="s"
                  :toggle="true"
                  :selected="albumTargetMode === 'custom' || !!albumNameOrKey"
                  :variant="albumTargetMode === 'custom' || !!albumNameOrKey ? 'tonal' : 'outlined'"
                  @click="albumTargetMode = 'custom'"
                >
                  {{ t('dialogs.album.namedAlbum') }}
                </M3Button>
              </M3ButtonGroup>
            </div>

            <div
              v-if="albumTargetMode === 'custom' || albumNameOrKey"
              class="w-full text-left flex flex-col gap-2"
            >
              <M3TextField
                id="album-input"
                v-model="albumNameOrKey"
                :label="t('dialogs.album.inputLabel')"
                :placeholder="t('dialogs.album.inputPlaceholder')"
                variant="outlined"
                leading-icon="folder"
                autofocus
                @keydown.enter="confirmAlbumUpload"
              />
              <p class="m3-body-medium text-[var(--md-sys-color-on-surface-variant)] px-1 whitespace-normal break-words">
                {{ t('dialogs.album.helpText') }}
              </p>
              <div class="px-1 text-left">
                <button
                  type="button"
                  class="inline-flex items-center gap-1.5 m3-label-large text-[var(--md-sys-color-primary)] hover:underline focus-visible:outline-[2px] focus-visible:outline-[var(--md-sys-color-primary)] rounded cursor-pointer"
                  @click="showAlbumKeyHelp = !showAlbumKeyHelp"
                >
                  <M3Icon
                    name="help_outline"
                    :size="15"
                  />
                  <span>{{ t('dialogs.album.whereKey') }}</span>
                </button>
                <div
                  v-if="showAlbumKeyHelp"
                  class="mt-2 p-3.5 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] m3-body-medium text-[var(--md-sys-color-on-surface-variant)] whitespace-normal break-words leading-relaxed"
                >
                  {{ t('dialogs.album.keyHelp') }}
                </div>
              </div>

              <!-- Editable Nickname if using an AF1Qip album key -->
              <div
                v-if="isInputAnAlbumKey"
                class="flex flex-col gap-2 rounded-[var(--md-sys-shape-corner-large)] bg-[var(--md-sys-color-surface-container)] p-4 text-left mt-1"
              >
                <div class="flex flex-col gap-0.5">
                  <span class="m3-title-medium text-[var(--md-sys-color-on-surface)]">
                    {{ t('dialogs.album.nickname') }}
                  </span>
                  <span class="m3-body-medium text-[var(--md-sys-color-on-surface-variant)]">
                    {{ t('dialogs.album.nicknameSubtitle') }}
                  </span>
                </div>
                <div class="pt-2">
                  <M3TextField
                    id="album-nickname-input"
                    v-model="albumNickname"
                    :label="t('dialogs.album.nicknameLabel')"
                    :placeholder="t('dialogs.album.nicknamePlaceholder')"
                    variant="outlined"
                    leading-icon="label"
                    @keydown.enter="confirmAlbumUpload"
                  />
                </div>
              </div>
            </div>

            <!-- Recent Albums Quick-select Chips -->
            <div
              v-if="(albumTargetMode === 'custom' || albumNameOrKey) && recentAlbums.length > 0"
              class="flex w-full flex-col gap-2 text-left"
            >
              <span class="m3-label-large text-[var(--md-sys-color-on-surface-variant)] px-1">
                {{ t('dialogs.album.recentAlbums') }}
              </span>
              <div class="flex flex-wrap gap-1.5 max-h-24 overflow-y-auto">
                <M3Button
                  v-for="recent in recentAlbums"
                  :key="recent"
                  size="s"
                  :toggle="true"
                  :selected="albumNameOrKey === recent"
                  :variant="albumNameOrKey === recent ? 'tonal' : 'outlined'"
                  icon="folder"
                  @click="onSelectRecentAlbum(recent)"
                >
                  <span class="max-w-[130px] truncate">{{ albumNicknames[recent] || recent }}</span>
                  <span
                    class="ml-0.5 rounded-full p-0.5 opacity-60 hover:opacity-100 hover:bg-black/10 dark:hover:bg-white/10"
                    :title="t('dialogs.album.removeRecent')"
                    @click.stop="removeRecentAlbum(recent, $event)"
                  >
                    <M3Icon
                      name="close"
                      :size="14"
                    />
                  </span>
                </M3Button>
              </div>
            </div>

            <!-- M3E Action Row: right-aligned Text Cancel (non-destructive) + Primary Filled Pill -->
            <div class="flex w-full items-center justify-end gap-2 pt-1">
              <M3Button
                variant="text"
                size="s"
                @click="cancelAlbumUpload"
              >
                {{ t('dialogs.album.cancel') }}
              </M3Button>
              <M3Button
                variant="filled"
                size="m"
                :disabled="albumTargetMode === 'custom' && !albumNameOrKey.trim()"
                @click="confirmAlbumUpload"
              >
                {{ pendingFiles.length > 0 ? t('dialogs.album.startBackup') : t('dialogs.album.confirm') }}
              </M3Button>
            </div>
          </div>
        </div>
      </Transition>
    </Teleport>

    <!-- Edit Display Name Modal Dialog -->
    <EditDisplayNameModal
      v-model="showEditNameDialog"
      :account-email="displaySelectedOption"
      @saved="toast.success(t('accounts.toastNameUpdated'))"
      @reset="toast.success(t('accounts.toastNameReset'))"
    />

    <!-- Remove Account Modal Dialog -->
    <RemoveAccountModal
      v-model="showRemoveAccountConfirm"
      :account-email="accountToRemove"
      :loading="!!removingAccount"
      @confirm="handleConfirmRemoveAccount"
    />

    <!-- Review Files Before Upload Modal Pop-up -->
    <UploadReviewModal
      :open="showReviewModal && !!pendingReviewSummary"
      :summary="pendingReviewSummary"
      :include-subfolders="reviewIncludeSubfolders"
      :is-rescanning="isRescanningReview"
      @update:include-subfolders="handleReviewToggleSubfolders"
      @cancel="handleCancelReview"
      @confirm="handleConfirmReview"
    />

    <Teleport to="body">
      <Toaster
        position="bottom-center"
        rich-colors
        expand
        :visible-toasts="4"
      />
    </Teleport>

    <AppLaunchSplash
      :ready="isAppReady"
      @start="onLaunchStart"
      @settle="onLaunchSettle"
      @finish="onLaunchFinish"
    />

    <UpdateAvailableModal
      v-model="showStartupUpdateModal"
      :update-info="startupUpdateInfo"
    />
  </main>
</template>

<style scoped>
.m3-rail-logo {
  transition: transform var(--md-sys-motion-spatial-slow),
              opacity var(--md-sys-motion-effects);
}

.m3-nav-rail-btn,
.m3-nav-pill {
  transition: transform var(--md-sys-motion-spatial-fast),
              border-radius var(--md-sys-motion-spatial-fast),
              background-color var(--md-sys-motion-effects-fast),
              color var(--md-sys-motion-effects-fast);
}

.m3-nav-label-wrap {
  transition: max-height var(--md-sys-motion-spatial-fast),
              margin-top var(--md-sys-motion-spatial-fast),
              opacity var(--md-sys-motion-effects-fast);
}

.m3-avatar-trigger {
  transition: transform var(--md-sys-motion-spatial-fast),
              background-color var(--md-sys-motion-effects-fast),
              box-shadow var(--md-sys-motion-effects-fast);
}

.m3-avatar-overlay {
  transition: opacity var(--md-sys-motion-effects-fast);
}

.m3-surface-transition {
  transition: background-color var(--md-sys-motion-effects-fast),
              color var(--md-sys-motion-effects-fast);
}

.m3-expand-chevron {
  transition: transform var(--md-sys-motion-spatial-fast);
}

.m3-expand-collapse {
  transition: grid-template-rows var(--md-sys-motion-spatial),
              opacity var(--md-sys-motion-effects-fast);
}
</style>
