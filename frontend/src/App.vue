<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { useWindowSize } from '@vueuse/core'
import { useI18n } from 'vue-i18n'
import { setLocale } from './i18n'
import { toast } from 'vue-sonner'
import { Events } from '@wailsio/runtime'
import { ConfigManager } from '../bindings/app/core'
import type { LogEntry, UpdateInfo } from '../bindings/app/core/models'
import UpdateAvailableModal from './components/UpdateAvailableModal.vue'
import WhatsNewModal from './components/WhatsNewModal.vue'
import UploadReviewModal, { type ReviewSummary } from './components/UploadReviewModal.vue'
import { hasTauri, tauriInvoke } from './tauri-compat/wails-runtime'
import M3Button from './components/ui/M3Button.vue'
import M3ButtonGroup from './components/ui/M3ButtonGroup.vue'
import M3Chip from './components/ui/M3Chip.vue'
import M3IconButton from './components/ui/M3IconButton.vue'
import M3Shape from './components/ui/M3Shape.vue'
import M3TextField from './components/ui/M3TextField.vue'
import M3LoadingIndicator from './components/ui/M3LoadingIndicator.vue'
import M3WavyProgress from './components/ui/M3WavyProgress.vue'
import GoogleAuthSetup from './components/GoogleAuthSetup.vue'
import SettingsPanel from './SettingsPanel.vue'
import FoldersView from './FoldersView.vue'
import AlbumsView from './AlbumsView.vue'
import ActivityView from './ActivityView.vue'
import AboutView from './AboutView.vue'
import Upload from './Upload.vue'
import UploadResultsCard from './components/UploadResultsCard.vue'
import CircuitBreakerAlert from './components/CircuitBreakerAlert.vue'
import DeveloperView from './DeveloperView.vue'
import EditDisplayNameModal from './components/EditDisplayNameModal.vue'
import RemoveAccountModal from './components/RemoveAccountModal.vue'
import OnboardingWizard from './components/OnboardingWizard.vue'
import Toaster from './components/ui/sonner/Sonner.vue'
import AppLaunchSplash from './components/AppLaunchSplash.vue'
import LumenLogo from './components/LumenLogo.vue'
import AccountPickerMenu from './components/AccountPickerMenu.vue'
import M3Icon from './components/ui/M3Icon.vue'
import { launchReplayTrigger } from './utils/launchState'
import { uploadManager } from './utils/UploadManager'
import { detectDebugBuild, devOptionsState, initMockMode, isDevMode, mockProblems, mockState, setMockView } from './utils/mockMode'
import {
  preferencesState,
  refreshLastUpdateCheck,
  refreshPreferences,
  setMinimizeToTray,
  setNotifyOnComplete,
  setOnboardingCompleted,
  setSaver,
  setUseQuota,
} from './utils/configStore'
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
  if (!hasTauri() && isDevMode()) {
    const items = files.map((filePath, idx) => {
      const normalized = filePath.replace(/\\/g, '/')
      const name = normalized.split('/').pop() || `Item_${idx + 1}.jpg`
      return {
        name,
        path: filePath,
        sizeBytes: 3_450_000 + idx * 820_000,
      }
    })
    const summary: ReviewSummary = {
      items,
      totalCount: items.length,
      totalBytes: items.reduce((acc, item) => acc + item.sizeBytes, 0),
      hasFolder: files.some((p) => !/\.[a-z0-9]{2,5}$/i.test(p)),
    }
    if (seq !== reviewScanSeq) {
      return null
    }
    if (isRescan) {
      pendingReviewSummary.value = summary
    }
    return summary
  }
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

async function initiateUpload(files: string[], opts?: { forceReview?: boolean }) {
  if (!files || files.length === 0) return
  if (notifyIfUploadBlocked()) return

  let cfg: Awaited<ReturnType<typeof ConfigManager.GetSettings>> | null = null
  try {
    cfg = await ConfigManager.GetSettings()
    isDryRunEnabled.value = !!cfg.dryRun
  } catch (err) {
    console.debug('Could not read settings before upload:', err)
  }

  if (opts?.forceReview || isDryRunEnabled.value) {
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

// Navigation state: upload, folders, albums, activity, accounts, settings, or about
export type LumenTab = 'upload' | 'folders' | 'albums' | 'activity' | 'accounts' | 'settings' | 'about' | 'developer'
const activeTab = ref<LumenTab>('upload')
const tabOrder = computed<readonly LumenTab[]>(() =>
  devOptionsState.unlocked
    ? ['upload', 'folders', 'albums', 'activity', 'accounts', 'settings', 'about', 'developer']
    : ['upload', 'folders', 'albums', 'activity', 'accounts', 'settings', 'about']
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
const compactAccountTriggerRef = ref<HTMLButtonElement | null>(null)
const accountChipContainerRef = ref<HTMLElement | null>(null)

function switchAccount(email: string) {
  displaySelectedOption.value = email
  isAccountMenuOpen.value = false
}

// Adaptive window size class (Collapsed rail 600-1199px, Expanded rail >= 1200px)
const { width: windowWidth, height: windowHeight } = useWindowSize()
const isCompactHeight = computed(() => windowHeight.value > 0 && windowHeight.value < 480)
const activeAccountAnchorEl = computed(() =>
  windowWidth.value < 600 ? compactAccountTriggerRef.value : accountTriggerRef.value
)
const isSidebarCollapsedByUser = ref<boolean | null>(null)
const isSidebarExpanded = computed({
  get() {
    if (isSidebarCollapsedByUser.value !== null) {
      return !isSidebarCollapsedByUser.value
    }
    return windowWidth.value >= 1200
  },
  set(val: boolean) {
    isSidebarCollapsedByUser.value = !val
  },
})

function toggleSidebar() {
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

// Activity / session counters & Developer live logs
const activityLogs = ref<LogEntry[]>([])
const sessionProcessedCount = ref(0)
const sessionSkippedCount = ref(0)

const displayProcessedCount = computed(() => {
  if (mockState.enabled && sessionProcessedCount.value === 0) {
    return 170
  }
  return sessionProcessedCount.value
})

const displayProblemCount = computed(() => {
  if (mockState.enabled && logProblemCount.value === 0) {
    return mockProblems.length
  }
  return logProblemCount.value
})

async function refreshProblemCount() {
  try {
    const problems = await ConfigManager.GetProblemLogs()
    logProblemCount.value = problems?.length || 0
  } catch (err) {
    console.debug('Failed to refresh problem logs:', err)
  }
}

async function loadActivityLogs() {
  try {
    const entries = await ConfigManager.GetLogEntries(200, 'ALL')
    sessionProcessedCount.value = 0
    sessionSkippedCount.value = 0
    if (entries && entries.length > 0) {
      activityLogs.value = entries
      for (const entry of entries) {
        if (entry.outcome === 'UPLOADED') {
          sessionProcessedCount.value++
        } else if (entry.outcome?.startsWith('SKIPPED')) {
          sessionSkippedCount.value++
        }
      }
    } else {
      activityLogs.value = []
    }
  } catch (err) {
    console.debug('Failed to load activity logs:', err)
  }
}

function handleActivityHistoryCleared() {
  activityLogs.value = []
  logProblemCount.value = 0
  sessionProcessedCount.value = 0
  sessionSkippedCount.value = 0
}

async function clearBackupHistory() {
  try {
    await ConfigManager.ClearBackupHistory()
    await ConfigManager.ClearLogEntries()
  } catch (err) {
    console.warn('Failed to clear backup history:', err)
    toast.error(t('settings.saveFailed'))
    return
  }
  handleActivityHistoryCleared()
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

function isReducedMotionPreferred(): boolean {
  return typeof window !== 'undefined' && Boolean(window.matchMedia?.('(prefers-reduced-motion: reduce)')?.matches)
}

watch(themePulseCounter, () => {
  if (!isReducedMotionPreferred()) {
    railLogoRotation.value += 360
  }
})

function handleRailLogoClick() {
  if (!isReducedMotionPreferred()) {
    railLogoRotation.value += 360
  }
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

let accountSwitchSeq = 0

watch(selectedOption, async (newValue) => {
  const seq = ++accountSwitchSeq
  if (newValue) {
    void uploadManager.syncAccountBlockedFor(newValue)
    updateCustomAvatar(newValue)
    try {
      await ConfigManager.SetSelected(newValue)
      if (seq !== accountSwitchSeq) return
      await updateTokenBindingPrompt(newValue)
      if (seq !== accountSwitchSeq) return
      const nicknames = (await ConfigManager.GetAlbumNicknames(newValue)) || {}
      if (seq !== accountSwitchSeq) return
      albumNicknames.value = nicknames
      console.log('Successfully updated selected value:', newValue)
    } catch (error) {
      if (seq !== accountSwitchSeq) return
      console.error('Failed to update selected value:', error)
      toast.error(t('accounts.toastSelectError'))
    }
  } else {
    void uploadManager.syncAccountBlockedFor('')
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

  if (dropZone === 'external') {
    activeTab.value = 'upload'
    await nextTick()
  }

  if (isDevMode() && mockState.enabled && dropZone !== 'external') {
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
    await initiateUpload(files, { forceReview: dropZone === 'external' })
  }
}

async function openExternalLaunchFiles(files: string[], dropZone = 'external') {
  if (!Array.isArray(files) || files.length === 0) return
  activeTab.value = 'upload'
  await nextTick()
  if (displayOptions.value.length === 0) {
    toast.info(t('accounts.signInPrompt'))
    openAccountSetup()
    return
  }
  if (notifyIfUploadBlocked()) return
  await handleFilesDropped(files, dropZone)
}

const onDropZoneDrop = (e: DragEvent) => {
  e.preventDefault()
  dragCounter = 0
  isNativeDragging = false
  isDraggingFiles.value = false
  if (notifyIfUploadBlocked()) return
  if (e.dataTransfer?.files && e.dataTransfer.files.length > 0) {
    const fileList = Array.from(e.dataTransfer.files) as Array<File & { path?: string }>
    const paths = fileList.map((f) => f.path).filter((p): p is string => Boolean(p))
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

async function removeRecentAlbum(name: string, e?: Event) {
  e?.stopPropagation()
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
  try {
    await ConfigManager.StartWatchedFolderUpload(folderPath)
    activeTab.value = 'upload'
  } catch (err) {
    console.error('Failed to start watched folder backup:', err)
    toast.error(t('backup.toastStartFailed'), {
      description: err instanceof Error ? err.message : String(err),
    })
  }
}

const isPickingMedia = ref(false)

async function handleAccountAdded(email?: string) {
  const prevSelected = selectedOption.value
  if (email) {
    uploadManager.clearAccountBlocked(email)
  }
  await refreshCredentials()
  if (selectedOption.value && selectedOption.value === prevSelected) {
    void uploadManager.syncAccountBlockedFor(selectedOption.value)
  }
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
const showWhatsNewModal = ref(false)
const whatsNewVersion = ref('')
let whatsNewChecked = false
const showOnboardingWizard = ref(false)
const watchedFoldersList = ref<string[]>([])
let onboardingAutoChecked = false
const eventUnlisteners: Array<() => void> = []
let isAppUnmounted = false

async function refreshWatchedFolders() {
  try {
    const configs = await ConfigManager.GetWatchedFolderConfigs()
    if (Array.isArray(configs) && configs.length > 0) {
      watchedFoldersList.value = configs.map((c) => c.path).filter(Boolean)
      return
    }
    const folders = await ConfigManager.GetWatchedFolders()
    watchedFoldersList.value = Array.isArray(folders) ? folders : []
  } catch {
    watchedFoldersList.value = []
  }
}

function openOnboardingWizard() {
  void refreshWatchedFolders()
  showOnboardingWizard.value = true
}

async function handleOnboardingComplete() {
  showOnboardingWizard.value = false
  try {
    await setOnboardingCompleted(true)
  } catch {
    // Ignore in mock/test environments
  }
}

async function handleOnboardingPickFolder() {
  try {
    const folder = await ConfigManager.PickWatchedFolder()
    if (!folder || !folder.trim()) return
    const cleaned = folder.trim()
    if (!watchedFoldersList.value.includes(cleaned)) {
      await ConfigManager.AddWatchedFolder(cleaned)
    }
    await refreshWatchedFolders()
  } catch (err) {
    console.error('Failed to add watched folder during onboarding:', err)
    toast.error(t('folders.toastFolderAddError'))
  }
}

async function handleOnboardingUpdateQuality(mode: 'original' | 'saver' | 'quota') {
  try {
    if (mode === 'saver') {
      await setSaver(true)
    } else if (mode === 'quota') {
      await setUseQuota(true)
    } else {
      if (preferencesState.saver) await setSaver(false)
      if (preferencesState.useQuota) await setUseQuota(false)
    }
  } catch {
    toast.error(t('settings.saveFailed'))
  }
}

async function handleOnboardingUpdateMinimizeToTray(enabled: boolean) {
  try {
    await setMinimizeToTray(enabled)
  } catch {
    toast.error(t('settings.saveFailed'))
  }
}

async function handleOnboardingUpdateNotifyOnComplete(enabled: boolean) {
  try {
    await setNotifyOnComplete(enabled)
  } catch {
    toast.error(t('settings.saveFailed'))
  }
}

function normalizeVersionParts(raw: string): number[] {
  const cleaned = raw.trim().replace(/^v/i, '').replace(/-dev$/i, '').split('-')[0] || ''
  return cleaned
    .split('.')
    .map((p) => Number.parseInt(p, 10))
    .map((n) => (Number.isFinite(n) && n >= 0 ? n : 0))
}

function isSemverGreater(current: string, lastSeen: string): boolean {
  const a = normalizeVersionParts(current)
  const b = normalizeVersionParts(lastSeen)
  const len = Math.max(a.length, b.length, 3)
  for (let i = 0; i < len; i++) {
    const av = a[i] ?? 0
    const bv = b[i] ?? 0
    if (av > bv) return true
    if (av < bv) return false
  }
  return false
}

async function checkWhatsNewOnStartup() {
  if (whatsNewChecked || isAppUnmounted) return
  whatsNewChecked = true
  try {
    const [currentVersion, lastSeenVersion] = await Promise.all([
      ConfigManager.GetAppVersion(),
      ConfigManager.GetLastSeenVersion(),
    ])
    if (isAppUnmounted || !currentVersion) return
    whatsNewVersion.value = currentVersion
    if (!lastSeenVersion || !lastSeenVersion.trim()) {
      await ConfigManager.SetLastSeenVersion(currentVersion)
      return
    }
    if (isSemverGreater(currentVersion, lastSeenVersion)) {
      if (!showStartupUpdateModal.value && !showOnboardingWizard.value) {
        showWhatsNewModal.value = true
        await ConfigManager.SetLastSeenVersion(currentVersion)
      }
    }
  } catch (err) {
    console.debug('What\'s New startup check skipped:', err)
  }
}

watch(
  () => isAppReady.value && !isSplashActive.value,
  (readyAndSettled) => {
    if (readyAndSettled) {
      let openingOnboarding = false
      if (!onboardingAutoChecked) {
        onboardingAutoChecked = true
        if (
          isAppReady.value &&
          !preferencesState.onboardingCompleted &&
          options.value.length === 0 &&
          !mockState.enabled
        ) {
          openingOnboarding = true
          openOnboardingWizard()
        }
      }
      if (!openingOnboarding && !showOnboardingWizard.value) {
        void checkWhatsNewOnStartup()
      }
    }
  },
  { immediate: true },
)

onMounted(async () => {
  await detectDebugBuild()
  if (isAppUnmounted) return
  initMockMode()
  await refreshCredentials()
  if (isAppUnmounted) return
  await refreshPreferences()
  if (isAppUnmounted) return
  await refreshWatchedFolders()
  if (isAppUnmounted) return
  await loadActivityLogs()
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
    Events.On('folder-watch:detected', (event: { data: { count?: number; files?: string[] } }) => {
      const payload = event?.data
      const count = payload?.count || (Array.isArray(payload?.files) ? payload.files.length : 1)
      toast.info(t('backup.toastAutoWatchDetected', { count }))
    }),
    Events.On('app:update-available', (event: { data: UpdateInfo }) => {
      void refreshLastUpdateCheck()
      if (event?.data?.hasUpdate) {
        showWhatsNewModal.value = false
        startupUpdateInfo.value = event.data
        showStartupUpdateModal.value = true
      }
    }),
    Events.On('tray:upload-files', () => {
      activeTab.value = 'upload'
      if (displayOptions.value.length === 0) {
        openAccountSetup()
        return
      }
      void handlePickFiles()
    }),
    Events.On('tray:pause-changed', (event: { data: boolean }) => {
      uploadManager.state.isPaused = Boolean(event?.data)
    }),
    Events.On('tray:watcher-changed', (event: { data: boolean }) => {
      preferencesState.watchFoldersEnabled = Boolean(event?.data)
    }),
    Events.On('external-files-opened', (event: { data: { files?: string[]; dropZone?: string } }) => {
      const payload = event?.data
      if (payload?.files && payload.files.length > 0) {
        void openExternalLaunchFiles(payload.files, payload.dropZone || 'external')
      }
    }),
    Events.On('history:updated', () => {
      void refreshProblemCount()
    }),
  )

  if (import.meta.env.DEV) {
    (window as Window & { __simulateExternalFiles?: (files: string[]) => Promise<void> }).__simulateExternalFiles = (files: string[]) =>
      openExternalLaunchFiles(files, 'external')
  }

  onGlobalKeydown = (e: KeyboardEvent) => {
    const isDevToolsShortcut =
      e.key === 'F12' ||
      (e.ctrlKey && e.shiftKey && (e.key === 'I' || e.key === 'i')) ||
      (e.metaKey && e.altKey && (e.key === 'I' || e.key === 'i')) ||
      (e.metaKey && e.shiftKey && (e.key === 'I' || e.key === 'i'))
    if (isDevToolsShortcut) {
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

  void refreshProblemCount()

  eventUnlisteners.push(
    Events.On('log:entry', (event: { data: LogEntry }) => {
      const entry = event.data
      if (!entry) return
      activityLogs.value.unshift(entry)
      if (entry.level === 'WARN' || entry.level === 'ERROR') {
        logProblemCount.value++
      }
      if (entry.outcome === 'UPLOADED') {
        sessionProcessedCount.value++
      } else if (entry.outcome?.startsWith('SKIPPED')) {
        sessionSkippedCount.value++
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

  try {
    const pendingLaunchFiles = await ConfigManager.TakePendingLaunchFiles()
    if (!isAppUnmounted && pendingLaunchFiles && pendingLaunchFiles.length > 0) {
      void openExternalLaunchFiles(pendingLaunchFiles, 'external')
    }
  } catch (err) {
    console.debug('Failed to take pending launch files:', err)
  }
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
    <!-- Compact Top App Bar (< 600px): Brand Mark + About / Developer + Account Picker -->
    <header
      class="m3-compact-top-bar flex min-[600px]:hidden h-14 w-full shrink-0 items-center justify-between bg-[var(--md-sys-color-surface-container)] px-3 select-none z-20"
      style="--wails-draggable: drag"
    >
      <div
        class="flex items-center gap-2.5 min-w-0"
        style="--wails-draggable: none"
      >
        <div
          id="compact-app-logo"
          class="flex size-9 shrink-0 items-center justify-center transition-opacity duration-[var(--md-sys-motion-duration-effects)] ease-[var(--md-sys-motion-easing-effects)]"
          :class="isSplashActive ? 'opacity-0' : 'opacity-100'"
        >
          <LumenLogo :size="28" />
        </div>
        <span class="m3-title-medium text-[var(--md-sys-color-on-surface)] truncate">
          Lumen
        </span>
      </div>

      <div
        class="flex items-center gap-0.5 shrink-0"
        style="--wails-draggable: none"
      >
        <M3IconButton
          v-if="devOptionsState.unlocked"
          data-nav-tab="developer"
          icon="terminal"
          :variant="activeTab === 'developer' ? 'tonal' : 'standard'"
          size="s"
          class="m3-compact-top-btn"
          :title="t('nav.developer')"
          :aria-label="t('nav.developer')"
          :aria-current="activeTab === 'developer' ? 'page' : undefined"
          @click="activeTab = 'developer'"
        />

        <M3IconButton
          data-nav-tab="albums"
          icon="photo_library"
          :variant="activeTab === 'albums' ? 'tonal' : 'standard'"
          size="s"
          class="m3-compact-top-btn"
          :title="t('nav.albums')"
          :aria-label="t('nav.albums')"
          :aria-current="activeTab === 'albums' ? 'page' : undefined"
          @click="activeTab = 'albums'"
        />

        <M3IconButton
          data-nav-tab="about"
          icon="info"
          :variant="activeTab === 'about' ? 'tonal' : 'standard'"
          size="s"
          class="m3-compact-top-btn"
          :title="t('nav.about')"
          :aria-label="t('nav.about')"
          :aria-current="activeTab === 'about' ? 'page' : undefined"
          @click="activeTab = 'about'"
        />

        <button
          ref="compactAccountTriggerRef"
          type="button"
          class="m3-compact-top-btn m3-avatar-trigger flex size-12 items-center justify-center rounded-full cursor-pointer"
          :class="isAccountMenuOpen
            ? 'bg-[var(--md-sys-color-secondary-container)]'
            : 'hover:bg-[var(--md-sys-color-surface-container-high)]'"
          :title="displaySelectedOption ? `${t('accounts.activeAccount')}: ${displaySelectedOption}` : t('accounts.noAccountSelected')"
          :aria-label="t('accounts.accountOptionsAria')"
          aria-haspopup="menu"
          :aria-expanded="isAccountMenuOpen"
          @click="isAccountMenuOpen = !isAccountMenuOpen"
        >
          <div
            class="size-8 rounded-full flex items-center justify-center m3-label-large overflow-hidden"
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
              :size="18"
            />
          </div>
        </button>
      </div>
    </header>

    <!-- Navigation Rail (M3 Expressive Style: Collapsed 96px on 600-1199px, Expanded 228px on >=1200px) -->
    <nav
      data-nav-rail="true"
      class="m3-nav-rail hidden min-[600px]:flex h-full shrink-0 flex-col justify-between bg-[var(--md-sys-color-surface-container)] py-4 select-none z-20"
      :class="{ 'is-expanded': isSidebarExpanded }"
      style="contain: layout style; --wails-draggable: drag"
      :aria-label="t('nav.ariaLabel')"
    >
      <!-- Top App Mark & Rail Items -->
      <div
        class="m3-nav-rail-list flex w-full flex-col items-stretch"
        :class="isSidebarExpanded ? 'gap-2' : 'gap-1'"
        style="--wails-draggable: none"
      >
        <!-- Brand Mark + Collapse/Expand Toggle -->
        <div class="m3-rail-header relative w-full shrink-0 mb-1">
          <div class="m3-rail-brand">
            <button
              id="rail-app-logo"
              type="button"
              class="m3-rail-logo no-state-layer flex size-12 shrink-0 items-center justify-center cursor-pointer bg-transparent rounded-full select-none"
              :class="isSplashActive ? 'opacity-0' : 'opacity-100'"
              :style="{
                transform: `rotate(${railLogoRotation}deg)`,
                transformOrigin: 'center center',
              }"
              :title="t('nav.appTitle')"
              :aria-label="t('nav.appAriaLabel')"
              @click="handleRailLogoClick"
            >
              <LumenLogo :size="40" />
            </button>
            <span class="m3-rail-brand-text m3-title-large text-[var(--md-sys-color-on-surface)] font-semibold">
              Lumen
            </span>
          </div>

          <M3IconButton
            :icon="isSidebarExpanded ? 'menu_open' : 'menu'"
            variant="standard"
            size="s"
            class="m3-rail-toggle"
            :aria-label="isSidebarExpanded ? t('nav.collapseRail') : t('nav.expandRail')"
            :aria-expanded="isSidebarExpanded"
            @click="toggleSidebar"
          />
        </div>

        <!-- 1. Backup Item -->
        <button
          type="button"
          data-nav-tab="upload"
          class="m3-nav-rail-btn nav-rail-item no-state-layer group relative flex flex-col items-center justify-center w-full min-h-12 rounded-[var(--md-sys-shape-corner-extra-large)] cursor-pointer"
          :class="{ 'is-selected': activeTab === 'upload' }"
          :title="t('nav.backup')"
          :aria-label="t('nav.backup')"
          :aria-current="activeTab === 'upload' ? 'page' : undefined"
          @click="activeTab = 'upload'"
        >
          <div
            class="m3-nav-indicator m3-interactive"
            :class="activeTab === 'upload'
              ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
              : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)] group-hover:text-[var(--md-sys-color-on-surface)]'"
          >
            <M3Icon
              name="cloud_upload"
              :filled="activeTab === 'upload'"
              :size="24"
              class="shrink-0 relative z-[1]"
            />
            <span
              class="m3-nav-expanded-label m3-label-large m3-grad-interactive relative z-[1]"
              :class="activeTab === 'upload' ? 'm3-label-large-emphasized text-[var(--md-sys-color-on-secondary-container)]' : ''"
            >
              {{ t('nav.backup') }}
            </span>
          </div>
          <div
            class="m3-nav-collapsed-label"
            :class="{ 'is-visible': !isSidebarExpanded }"
          >
            <span
              class="m3-rail-label m3-grad-interactive block w-full max-w-[84px] truncate text-center"
              :class="activeTab === 'upload'
                ? 'm3-label-medium-emphasized text-[var(--md-sys-color-on-surface)]'
                : 'text-[var(--md-sys-color-on-surface-variant)]'"
            >
              {{ t('nav.backup') }}
            </span>
          </div>
        </button>

        <!-- 2. Folders Item -->
        <button
          type="button"
          data-nav-tab="folders"
          class="m3-nav-rail-btn nav-rail-item no-state-layer group relative flex flex-col items-center justify-center w-full min-h-12 rounded-[var(--md-sys-shape-corner-extra-large)] cursor-pointer"
          :class="{ 'is-selected': activeTab === 'folders' }"
          :title="t('nav.folders')"
          :aria-label="t('nav.folders')"
          :aria-current="activeTab === 'folders' ? 'page' : undefined"
          @click="activeTab = 'folders'"
        >
          <div
            class="m3-nav-indicator m3-interactive"
            :class="activeTab === 'folders'
              ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
              : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)] group-hover:text-[var(--md-sys-color-on-surface)]'"
          >
            <M3Icon
              name="folder"
              :filled="activeTab === 'folders'"
              :size="24"
              class="shrink-0 relative z-[1]"
            />
            <span
              class="m3-nav-expanded-label m3-label-large m3-grad-interactive relative z-[1]"
              :class="activeTab === 'folders' ? 'm3-label-large-emphasized text-[var(--md-sys-color-on-secondary-container)]' : ''"
            >
              {{ t('nav.folders') }}
            </span>
          </div>
          <div
            class="m3-nav-collapsed-label"
            :class="{ 'is-visible': !isSidebarExpanded }"
          >
            <span
              class="m3-rail-label m3-grad-interactive block w-full max-w-[84px] truncate text-center"
              :class="activeTab === 'folders'
                ? 'm3-label-medium-emphasized text-[var(--md-sys-color-on-surface)]'
                : 'text-[var(--md-sys-color-on-surface-variant)]'"
            >
              {{ t('nav.folders') }}
            </span>
          </div>
        </button>

        <!-- 2b. Albums Item -->
        <button
          type="button"
          data-nav-tab="albums"
          class="m3-nav-rail-btn nav-rail-item no-state-layer group relative flex flex-col items-center justify-center w-full min-h-12 rounded-[var(--md-sys-shape-corner-extra-large)] cursor-pointer"
          :class="{ 'is-selected': activeTab === 'albums' }"
          :title="t('nav.albums')"
          :aria-label="t('nav.albums')"
          :aria-current="activeTab === 'albums' ? 'page' : undefined"
          @click="activeTab = 'albums'"
        >
          <div
            class="m3-nav-indicator m3-interactive"
            :class="activeTab === 'albums'
              ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
              : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)] group-hover:text-[var(--md-sys-color-on-surface)]'"
          >
            <M3Icon
              name="photo_library"
              :filled="activeTab === 'albums'"
              :size="24"
              class="shrink-0 relative z-[1]"
            />
            <span
              class="m3-nav-expanded-label m3-label-large m3-grad-interactive relative z-[1]"
              :class="activeTab === 'albums' ? 'm3-label-large-emphasized text-[var(--md-sys-color-on-secondary-container)]' : ''"
            >
              {{ t('nav.albums') }}
            </span>
          </div>
          <div
            class="m3-nav-collapsed-label"
            :class="{ 'is-visible': !isSidebarExpanded }"
          >
            <span
              class="m3-rail-label m3-grad-interactive block w-full max-w-[84px] truncate text-center"
              :class="activeTab === 'albums'
                ? 'm3-label-medium-emphasized text-[var(--md-sys-color-on-surface)]'
                : 'text-[var(--md-sys-color-on-surface-variant)]'"
            >
              {{ t('nav.albums') }}
            </span>
          </div>
        </button>

        <!-- 3. Activity Item -->
        <button
          type="button"
          data-nav-tab="activity"
          class="m3-nav-rail-btn nav-rail-item no-state-layer group relative flex flex-col items-center justify-center w-full min-h-12 rounded-[var(--md-sys-shape-corner-extra-large)] cursor-pointer"
          :class="{ 'is-selected': activeTab === 'activity' }"
          :title="t('nav.activity')"
          :aria-label="t('nav.activity')"
          :aria-current="activeTab === 'activity' ? 'page' : undefined"
          @click="activeTab = 'activity'"
        >
          <div class="m3-nav-indicator-anchor relative flex items-center justify-center overflow-visible">
            <div
              class="m3-nav-indicator m3-interactive"
              :class="activeTab === 'activity'
                ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
                : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)] group-hover:text-[var(--md-sys-color-on-surface)]'"
            >
              <M3Icon
                name="list_alt"
                :filled="activeTab === 'activity'"
                :size="24"
                class="shrink-0 relative z-[1]"
              />
              <span
                class="m3-nav-expanded-label m3-label-large m3-grad-interactive relative z-[1]"
                :class="activeTab === 'activity' ? 'm3-label-large-emphasized text-[var(--md-sys-color-on-secondary-container)]' : ''"
              >
                {{ t('nav.activity') }}
              </span>
              <span
                v-if="displayProblemCount > 0"
                class="m3-nav-badge-expanded relative z-[1] flex h-4 items-center justify-center rounded-full bg-[var(--md-sys-color-error)] m3-badge-label text-[var(--md-sys-color-on-error)] shrink-0 overflow-hidden"
              >
                {{ displayProblemCount > 9 ? '9+' : displayProblemCount }}
              </span>
            </div>
            <span
              v-if="displayProblemCount > 0"
              class="m3-nav-badge-collapsed pointer-events-none absolute -top-1 right-1 z-[2] flex min-w-4 h-4 px-1 items-center justify-center rounded-full bg-[var(--md-sys-color-error)] m3-badge-label text-[var(--md-sys-color-on-error)]"
            >
              {{ displayProblemCount > 9 ? '9+' : displayProblemCount }}
            </span>
          </div>
          <div
            class="m3-nav-collapsed-label"
            :class="{ 'is-visible': !isSidebarExpanded }"
          >
            <span
              class="m3-rail-label m3-grad-interactive block w-full max-w-[84px] truncate text-center"
              :class="activeTab === 'activity'
                ? 'm3-label-medium-emphasized text-[var(--md-sys-color-on-surface)]'
                : 'text-[var(--md-sys-color-on-surface-variant)]'"
            >
              {{ t('nav.activity') }}
            </span>
          </div>
        </button>

        <!-- 4. Accounts Item -->
        <button
          type="button"
          data-nav-tab="accounts"
          class="m3-nav-rail-btn nav-rail-item no-state-layer group relative flex flex-col items-center justify-center w-full min-h-12 rounded-[var(--md-sys-shape-corner-extra-large)] cursor-pointer"
          :class="{ 'is-selected': activeTab === 'accounts' }"
          :title="t('nav.accounts')"
          :aria-label="t('nav.accounts')"
          :aria-current="activeTab === 'accounts' ? 'page' : undefined"
          @click="activeTab = 'accounts'"
        >
          <div
            class="m3-nav-indicator m3-interactive"
            :class="activeTab === 'accounts'
              ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
              : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)] group-hover:text-[var(--md-sys-color-on-surface)]'"
          >
            <M3Icon
              name="manage_accounts"
              :filled="activeTab === 'accounts'"
              :size="24"
              class="shrink-0 relative z-[1]"
            />
            <span
              class="m3-nav-expanded-label m3-label-large m3-grad-interactive relative z-[1]"
              :class="activeTab === 'accounts' ? 'm3-label-large-emphasized text-[var(--md-sys-color-on-secondary-container)]' : ''"
            >
              {{ t('nav.accounts') }}
            </span>
          </div>
          <div
            class="m3-nav-collapsed-label"
            :class="{ 'is-visible': !isSidebarExpanded }"
          >
            <span
              class="m3-rail-label m3-grad-interactive block w-full max-w-[84px] truncate text-center"
              :class="activeTab === 'accounts'
                ? 'm3-label-medium-emphasized text-[var(--md-sys-color-on-surface)]'
                : 'text-[var(--md-sys-color-on-surface-variant)]'"
            >
              {{ t('nav.accounts') }}
            </span>
          </div>
        </button>

        <!-- 5. Settings Item -->
        <button
          type="button"
          data-nav-tab="settings"
          class="m3-nav-rail-btn nav-rail-item no-state-layer group relative flex flex-col items-center justify-center w-full min-h-12 rounded-[var(--md-sys-shape-corner-extra-large)] cursor-pointer"
          :class="{ 'is-selected': activeTab === 'settings' }"
          :title="t('nav.settings')"
          :aria-label="t('nav.settings')"
          :aria-current="activeTab === 'settings' ? 'page' : undefined"
          @click="activeTab = 'settings'"
        >
          <div
            class="m3-nav-indicator m3-interactive"
            :class="activeTab === 'settings'
              ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
              : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)] group-hover:text-[var(--md-sys-color-on-surface)]'"
          >
            <M3Icon
              name="settings"
              :filled="activeTab === 'settings'"
              :size="24"
              class="shrink-0 relative z-[1]"
            />
            <span
              class="m3-nav-expanded-label m3-label-large m3-grad-interactive relative z-[1]"
              :class="activeTab === 'settings' ? 'm3-label-large-emphasized text-[var(--md-sys-color-on-secondary-container)]' : ''"
            >
              {{ t('nav.settings') }}
            </span>
          </div>
          <div
            class="m3-nav-collapsed-label"
            :class="{ 'is-visible': !isSidebarExpanded }"
          >
            <span
              class="m3-rail-label m3-grad-interactive block w-full max-w-[84px] truncate text-center"
              :class="activeTab === 'settings'
                ? 'm3-label-medium-emphasized text-[var(--md-sys-color-on-surface)]'
                : 'text-[var(--md-sys-color-on-surface-variant)]'"
            >
              {{ t('nav.settings') }}
            </span>
          </div>
        </button>

        <!-- 6. About Item -->
        <button
          type="button"
          data-nav-tab="about"
          class="m3-nav-rail-btn nav-rail-item no-state-layer group relative flex flex-col items-center justify-center w-full min-h-12 rounded-[var(--md-sys-shape-corner-extra-large)] cursor-pointer"
          :class="{ 'is-selected': activeTab === 'about' }"
          :title="t('nav.about')"
          :aria-label="t('nav.about')"
          :aria-current="activeTab === 'about' ? 'page' : undefined"
          @click="activeTab = 'about'"
        >
          <div
            class="m3-nav-indicator m3-interactive"
            :class="activeTab === 'about'
              ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
              : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)] group-hover:text-[var(--md-sys-color-on-surface)]'"
          >
            <M3Icon
              name="info"
              :filled="activeTab === 'about'"
              :size="24"
              class="shrink-0 relative z-[1]"
            />
            <span
              class="m3-nav-expanded-label m3-label-large m3-grad-interactive relative z-[1]"
              :class="activeTab === 'about' ? 'm3-label-large-emphasized text-[var(--md-sys-color-on-secondary-container)]' : ''"
            >
              {{ t('nav.about') }}
            </span>
          </div>
          <div
            class="m3-nav-collapsed-label"
            :class="{ 'is-visible': !isSidebarExpanded }"
          >
            <span
              class="m3-rail-label m3-grad-interactive block w-full max-w-[84px] truncate text-center"
              :class="activeTab === 'about'
                ? 'm3-label-medium-emphasized text-[var(--md-sys-color-on-surface)]'
                : 'text-[var(--md-sys-color-on-surface-variant)]'"
            >
              {{ t('nav.about') }}
            </span>
          </div>
        </button>

        <!-- 7. Developer Item (Visible only when unlocked) -->
        <button
          v-if="devOptionsState.unlocked"
          type="button"
          data-nav-tab="developer"
          class="m3-nav-rail-btn nav-rail-item no-state-layer group relative flex flex-col items-center justify-center w-full min-h-12 rounded-[var(--md-sys-shape-corner-extra-large)] cursor-pointer"
          :class="{ 'is-selected': activeTab === 'developer' }"
          :title="t('nav.developer')"
          :aria-label="t('nav.developer')"
          :aria-current="activeTab === 'developer' ? 'page' : undefined"
          @click="activeTab = 'developer'"
        >
          <div
            class="m3-nav-indicator m3-interactive"
            :class="activeTab === 'developer'
              ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
              : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)] group-hover:text-[var(--md-sys-color-on-surface)]'"
          >
            <M3Icon
              name="terminal"
              :filled="activeTab === 'developer'"
              :size="24"
              class="shrink-0 relative z-[1]"
            />
            <span
              class="m3-nav-expanded-label m3-label-large m3-grad-interactive relative z-[1]"
              :class="activeTab === 'developer' ? 'm3-label-large-emphasized text-[var(--md-sys-color-on-secondary-container)]' : ''"
            >
              {{ t('nav.developer') }}
            </span>
          </div>
          <div
            class="m3-nav-collapsed-label"
            :class="{ 'is-visible': !isSidebarExpanded }"
          >
            <span
              class="m3-rail-label m3-grad-interactive block w-full max-w-[84px] truncate text-center"
              :class="activeTab === 'developer'
                ? 'm3-label-medium-emphasized text-[var(--md-sys-color-on-surface)]'
                : 'text-[var(--md-sys-color-on-surface-variant)]'"
            >
              {{ t('nav.developer') }}
            </span>
          </div>
        </button>
      </div>

      <!-- Bottom: Account Chip (Avatar only when collapsed, Full Chip when expanded) & Popover Menu -->
      <div
        ref="accountChipContainerRef"
        class="relative flex w-full flex-col items-center justify-center"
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

        <!-- Account Trigger Button (Collapsed Avatar or Expanded Chip) -->
        <button
          ref="accountTriggerRef"
          type="button"
          class="m3-avatar-trigger m3-rail-account-trigger group relative flex items-center justify-start bg-[var(--md-sys-color-surface-container-high)] hover:bg-[var(--md-sys-color-surface-container-highest)] cursor-pointer text-left"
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
            class="size-9 shrink-0 rounded-full flex items-center justify-center m3-label-large overflow-hidden"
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
              :size="18"
            />
          </div>

          <div class="m3-account-chip-text flex flex-col min-w-0 overflow-hidden">
            <span class="m3-label-large text-[var(--md-sys-color-on-surface)] truncate">
              {{ displaySelectedOption ? displayNameFromEmail(displaySelectedOption) : t('accounts.noAccountSelected') }}
            </span>
            <span
              v-if="displaySelectedOption"
              class="m3-body-small text-[var(--md-sys-color-on-surface-variant)] truncate"
            >
              {{ displaySelectedOption }}
            </span>
          </div>

          <M3Icon
            name="unfold_more"
            :size="18"
            class="m3-account-chip-chevron shrink-0 text-[var(--md-sys-color-on-surface-variant)] overflow-hidden"
          />
        </button>

        <!-- Account Popover Menu as Teleported Overlay -->
        <AccountPickerMenu
          :open="isAccountMenuOpen"
          :anchor-el="activeAccountAnchorEl"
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
      <Transition
        name="m3-fade-through"
        mode="out-in"
      >
        <!-- View: Upload Tab -->
        <div
          v-if="activeTab === 'upload'"
          key="upload"
          data-tab="upload"
          class="m3-tab-pane flex h-full w-full flex-1 flex-col overflow-y-auto overflow-x-hidden p-6"
          style="--wails-draggable: none"
        >
          <div
            class="w-full mx-auto flex flex-col min-h-full grow shrink-0"
            :class="(uploadState.isUploading || (mockState.enabled && mockState.currentView === 'uploading'))
              ? 'max-w-[1600px]'
              : ((mockState.enabled && mockState.currentView === 'results') || (!mockState.enabled && (uploadState.uploadedFiles > 0 || uploadState.results.fail.length > 0)))
                ? 'max-w-4xl min-[1600px]:max-w-5xl'
                : 'max-w-[1120px]'"
          >
            <!-- 1. Indexing Loading Screen (When scanner is running before upload starts) -->
            <div
              v-if="uploadState.scanProgress.isScanning || (mockState.enabled && mockState.currentView === 'indexing')"
              class="w-full min-h-full grow shrink-0 flex flex-col py-6 px-4"
              style="--wails-draggable: none"
            >
              <div class="my-auto mx-auto w-full max-w-md rounded-[var(--md-sys-shape-corner-extra-large-increased)] bg-[var(--md-sys-color-surface-container)] p-8 sm:p-10 text-center shadow-[var(--md-sys-elevation-level2)] flex flex-col items-center justify-center gap-4">
                <!-- M3E Shape-Morphing Loading Indicator -->
                <M3Shape
                  name="soft-burst"
                  :size="56"
                  tone="primary"
                >
                  <M3LoadingIndicator
                    size="md"
                    color="var(--md-sys-color-on-primary-container)"
                  />
                </M3Shape>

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
              class="w-full min-h-full grow shrink-0 flex flex-col"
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
              class="w-full min-h-full grow shrink-0 flex flex-col py-6"
              style="--wails-draggable: none"
            >
              <div class="my-auto w-full flex flex-col gap-4">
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
            </div>

            <!-- 3. No account connected empty state -->
            <div
              v-else-if="(mockState.enabled && mockState.currentView === 'empty') || displayOptions.length === 0"
              class="m3-empty-account-hero flex w-full min-h-full grow shrink-0 flex-col py-6 px-4 sm:px-8 select-none"
              style="--wails-draggable: none"
            >
              <div class="my-auto mx-auto flex w-full flex-col items-center text-center">
                <M3Shape
                  name="12-sided-cookie"
                  hover-name="sunny"
                  :size="isCompactHeight ? 64 : 112"
                  tone="primary"
                  class="m3-empty-account-shape mb-6"
                >
                  <M3Icon
                    name="person_add"
                    :filled="true"
                    :size="isCompactHeight ? 30 : 48"
                  />
                </M3Shape>
                <h1 class="m3-empty-account-title m3-headline-large text-[var(--md-sys-color-on-surface)] select-none">
                  {{ t('backup.emptyAccountTitle') }}
                </h1>
                <p class="m3-empty-account-subtitle mt-3 m3-body-medium select-none max-w-md">
                  {{ t('backup.emptyAccountSubtitle') }}
                </p>
                <div class="m3-empty-account-chips mt-6 flex flex-wrap items-center justify-center gap-2">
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
                  :size="isCompactHeight ? 'm' : 'l'"
                  icon="person_add"
                  class="m3-empty-account-cta mt-8"
                  :aria-label="t('backup.addGoogleAccount')"
                  @click="openAccountSetup"
                >
                  <span>{{ t('backup.addGoogleAccount') }}</span>
                </M3Button>
                <p class="m3-empty-account-notice mt-4 m3-body-medium text-[var(--md-sys-color-on-surface-variant)] select-none">
                  {{ t('backup.featureCredentialsNotice') }}
                </p>
              </div>
            </div>

            <!-- 4. Empty State: Normal Drop View (with account connected, matching screen-upload-empty) -->
            <div
              v-else
              class="m3-upload-container flex flex-col min-h-full grow shrink-0 w-full py-2 select-none"
              style="--wails-draggable: none"
            >
              <div class="my-auto w-full flex flex-col">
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
                  class="w-full shrink-0 rounded-[var(--md-sys-shape-corner-large-increased)] bg-[var(--md-sys-color-warning-container)] p-4 mb-4 flex items-center justify-between gap-4"
                  style="--wails-draggable: none"
                >
                  <p class="m3-body-medium !text-[var(--md-sys-color-on-warning-container)]">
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

                <!-- Adaptive Two-Pane Layout (Container >= 840px: Primary Drop Zone + Supporting Readiness Panel) -->
                <div class="m3-upload-grid w-full">
                  <!-- Primary Pane: Big M3 Expressive Drop Card -->
                  <div
                    ref="dropZoneRef"
                    data-file-drop-target
                    data-drop-zone="regular"
                    class="drop-zone m3-drop-zone-card m3-drop-zone-glow group relative flex w-full min-h-[340px] flex-col items-center justify-center p-8 sm:p-10 text-center cursor-default select-none"
                    :class="[
                      isUploadBlocked
                        ? 'is-disabled opacity-38 pointer-events-none'
                        : isDraggingFiles && 'is-dragging',
                    ]"
                    style="--wails-draggable: none"
                    @dragenter.prevent="onDropZoneDragEnter"
                    @dragover.prevent="onDropZoneDragOver"
                    @dragleave.prevent="onDropZoneDragLeave"
                    @drop.prevent="onDropZoneDrop"
                    @click="clearDragState"
                  >
                    <!-- Persistent M3E Morphing Shape Hero Tile -->
                    <M3Shape
                      :name="isDraggingFiles ? 'very-sunny' : 'soft-burst'"
                      hover-name="sunny"
                      :size="80"
                      :tone="isDraggingFiles ? 'custom' : 'primary'"
                      :color="isDraggingFiles ? 'var(--md-sys-color-primary)' : undefined"
                      :content-color="isDraggingFiles ? 'var(--md-sys-color-on-primary)' : undefined"
                      class="m3-drop-zone-icon pointer-events-none mb-5"
                      :class="isDraggingFiles && 'is-dragging'"
                    >
                      <M3Icon
                        :name="isDraggingFiles ? 'arrow_downward' : 'add_photo_alternate'"
                        :filled="isDraggingFiles"
                        :size="isDraggingFiles ? 38 : 34"
                      />
                    </M3Shape>

                    <!-- Headline & Supporting Copy -->
                    <h2
                      class="m3-headline-small pointer-events-none select-none"
                      :class="isDraggingFiles ? 'text-[var(--md-sys-color-on-primary-container)]' : 'text-[var(--md-sys-color-on-surface)]'"
                    >
                      {{ isDraggingFiles ? t('backup.dropFiles') : t('dropzone.readyToBackup') }}
                    </h2>

                    <p
                      class="m3-body-medium pointer-events-none mt-1.5 max-w-[384px] select-none"
                      :class="isDraggingFiles ? '!text-[var(--md-sys-color-on-primary-container)]' : ''"
                    >
                      {{ isDraggingFiles ? t('backup.releaseFiles') : t('backup.dragPrompt') }}
                    </p>

                    <!-- Action buttons (collapsed & hidden smoothly while dragging over so icon + text center vertically) -->
                    <div
                      class="m3-drop-zone-actions flex w-full max-w-full flex-col items-center gap-3 overflow-hidden z-10"
                      :class="
                        isDraggingFiles
                          ? 'max-h-0 pt-0 pb-0 px-3 opacity-0 scale-95 pointer-events-none'
                          : 'max-h-64 pt-6 pb-1 px-3 opacity-100 scale-100'
                      "
                      style="--wails-draggable: none"
                    >
                      <!-- Connected button group (segmented) for Choose from Files / Choose folder -->
                      <M3ButtonGroup
                        :connected="true"
                        class="m3-upload-btn-group max-w-full"
                      >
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
                        class="max-w-full"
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
                    <!-- Active Account Header with Expressive Clover Badge -->
                    <div class="flex items-center gap-3.5 min-w-0">
                      <M3Shape
                        name="4-leaf-clover"
                        :size="48"
                        tone="primary"
                      >
                        <M3Icon
                          name="cloud_done"
                          :filled="true"
                          :size="22"
                        />
                      </M3Shape>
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

                    <!-- Nested Tonal Status Tiles (outer 28px - p-5 20px -> 8px small inner) -->
                    <div class="flex flex-col gap-2.5">
                      <div class="flex items-center justify-between gap-3 rounded-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-surface-container-high)] px-3.5 py-3">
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
                        class="m3-surface-transition flex w-full items-center justify-between gap-3 rounded-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-surface-container-high)] px-3.5 py-3 text-left hover:bg-[var(--md-sys-color-surface-container-highest)] cursor-pointer"
                        :disabled="isUploadBlocked"
                        :title="t('backup.albumButtonTitle')"
                        @click="openAlbumPrompt"
                      >
                        <span class="m3-body-medium shrink-0">{{ t('backup.featureAlbumOrg') }}</span>
                        <span class="m3-label-large text-[var(--md-sys-color-on-surface)] truncate">
                          {{ albumDisplayLabel }}
                        </span>
                      </button>

                      <div class="flex items-center justify-between gap-3 rounded-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-surface-container-high)] px-3.5 py-3">
                        <span class="m3-body-medium">{{ t('activity.processedThisSession') }}</span>
                        <span class="m3-label-large tabular-nums text-[var(--md-sys-color-on-surface)]">
                          {{ t('activity.filesCount', { count: displayProcessedCount }) }}
                        </span>
                      </div>
                    </div>

                    <!-- Local Credentials Footnote -->
                    <div class="flex items-center gap-2 px-1 m3-body-medium">
                      <M3Icon
                        name="verified_user"
                        :size="16"
                        class="shrink-0 text-[var(--md-sys-color-primary)]"
                      />
                      <span>{{ t('backup.credentialsStay') }}</span>
                    </div>
                  </aside>
                </div>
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
            @open-albums="activeTab = 'albums'"
          />
        </div>

        <!-- View: Albums Tab -->
        <div
          v-else-if="activeTab === 'albums'"
          key="albums"
          data-tab="albums"
          class="m3-tab-pane flex h-full w-full flex-1 flex-col overflow-y-auto overflow-x-hidden p-6"
          style="--wails-draggable: none"
        >
          <AlbumsView :key="displaySelectedOption + '-' + displayOptions.join(',')" />
        </div>

        <!-- View: Activity Tab -->
        <div
          v-else-if="activeTab === 'activity'"
          key="activity"
          data-tab="activity"
          class="m3-tab-pane flex h-full w-full flex-1 flex-col overflow-y-auto overflow-x-hidden p-6"
          style="--wails-draggable: none"
        >
          <ActivityView
            :session-processed-count="sessionProcessedCount"
            :session-skipped-count="sessionSkippedCount"
            @problem-count-changed="(count) => { logProblemCount = count }"
            @retry-started="activeTab = 'upload'"
            @history-cleared="handleActivityHistoryCleared"
          />
        </div>

        <!-- View: Accounts Tab (Task 2: 2-column grid on >=1100px) -->
        <div
          v-else-if="activeTab === 'accounts'"
          key="accounts"
          data-tab="accounts"
          class="m3-tab-pane flex h-full w-full flex-1 flex-col overflow-y-auto overflow-x-hidden p-6"
          style="--wails-draggable: none"
        >
          <div class="m3-accounts-container w-full max-w-[1400px] mx-auto flex flex-col gap-6">
            <!-- Header -->
            <div class="flex flex-wrap items-center justify-between gap-4">
              <div class="flex items-center gap-4 min-w-0">
                <M3Shape
                  name="puffy-diamond"
                  :size="48"
                  tone="primary"
                >
                  <M3Icon
                    name="manage_accounts"
                    :size="22"
                    :filled="true"
                  />
                </M3Shape>
                <div class="flex flex-col gap-0.5 min-w-0">
                  <h1 class="m3-headline-large text-[var(--md-sys-color-on-surface)]">
                    {{ t('accounts.title') }}
                  </h1>
                  <p class="m3-body-medium">
                    {{ t('accounts.subtitle') }}
                  </p>
                </div>
              </div>

              <M3Button
                variant="filled"
                size="m"
                icon="person_add"
                class="shrink-0"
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

            <!-- 2-column grid on Container >= 920px -->
            <div class="m3-accounts-grid gap-6 items-start">
              <!-- Left Column: Active Account Card -->
              <div
                v-if="displaySelectedOption"
                class="m3-active-account-card flex flex-col gap-4 rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container)] p-6"
              >
                <div class="flex items-center justify-between pb-1">
                  <span class="m3-label-small text-[var(--md-sys-color-primary)]">
                    {{ t('accounts.activeAccount') }}
                  </span>
                  <span class="rounded-full bg-[var(--md-sys-color-primary-container)] px-2.5 py-0.5 m3-label-small text-[var(--md-sys-color-on-primary-container)]">
                    {{ t('accounts.selected') }}
                  </span>
                </div>

                <div class="m3-active-account-body">
                  <div class="flex items-center gap-4 min-w-0 flex-1 w-full">
                    <button
                      type="button"
                      class="m3-avatar-trigger no-state-layer group/avatar relative size-16 shrink-0 cursor-pointer bg-transparent rounded-full hover:scale-105"
                      :title="t('accounts.changePhotoTitle')"
                      :aria-label="t('accounts.changePhotoTitle')"
                      @click="triggerAvatarUpload"
                    >
                      <M3Shape
                        name="6-sided-cookie"
                        hover-name="circle"
                        :size="64"
                        :mask="true"
                        :interactive="false"
                      >
                        <div
                          class="relative flex size-full items-center justify-center"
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
                          <span
                            v-else
                            class="flex size-full items-center justify-center m3-headline-small"
                          >
                            {{ getEmailInitial(displaySelectedOption) }}
                          </span>
                          <div class="m3-avatar-overlay absolute inset-0 flex items-center justify-center bg-[var(--md-sys-color-inverse-surface)] opacity-0 group-hover/avatar:opacity-90">
                            <M3Icon
                              name="photo_camera"
                              :size="18"
                              class="text-[var(--md-sys-color-inverse-on-surface)]"
                            />
                          </div>
                        </div>
                      </M3Shape>
                    </button>

                    <div class="flex flex-col min-w-0 flex-1">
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

                  <M3ButtonGroup class="flex-wrap max-w-full shrink-0">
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
                  </M3ButtonGroup>
                </div>
              </div>

              <!-- Prompt if no account active -->
              <div
                v-else
                class="flex flex-col items-center justify-center gap-2 p-8 text-center rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container)]"
              >
                <M3Shape
                  name="ghost-ish"
                  :size="64"
                  tone="surface-high"
                  class="mb-1"
                >
                  <M3Icon
                    name="no_accounts"
                    :size="30"
                  />
                </M3Shape>
                <p class="m3-title-medium text-[var(--md-sys-color-on-surface)]">
                  {{ t('accounts.noAccountSelected') }}
                </p>
                <p class="m3-body-medium">
                  {{ t('accounts.signInPrompt') }}
                </p>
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
                  <M3Shape
                    name="ghost-ish"
                    :size="64"
                    tone="surface-high"
                    class="mb-1"
                  >
                    <M3Icon
                      name="no_accounts"
                      :size="30"
                    />
                  </M3Shape>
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
                  class="flex flex-col gap-1"
                >
                  <div
                    v-for="opt in displayOptions"
                    :key="opt"
                    class="flex flex-wrap items-center justify-between gap-3 rounded-[var(--md-sys-shape-corner-extra-small)] first:rounded-t-[var(--md-sys-shape-corner-medium)] last:rounded-b-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container-low)] px-4 py-3.5"
                  >
                    <div class="flex items-center gap-3.5 min-w-[180px] flex-1">
                      <div
                        class="size-10 shrink-0 rounded-[var(--md-sys-shape-corner-small)] flex items-center justify-center m3-title-medium overflow-hidden"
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
                        >
                        <span v-else>
                          {{ getEmailInitial(opt) }}
                        </span>
                      </div>
                      <div class="flex flex-col min-w-0 flex-1">
                        <div class="flex items-center gap-2">
                          <span class="truncate m3-title-medium text-[var(--md-sys-color-on-surface)]">
                            {{ displayNameFromEmail(opt) }}
                          </span>
                          <span
                            v-if="opt === displaySelectedOption"
                            class="shrink-0 rounded-full bg-[var(--md-sys-color-primary-container)] px-2 py-0.5 m3-label-small text-[var(--md-sys-color-on-primary-container)]"
                          >
                            {{ t('accounts.active') }}
                          </span>
                        </div>
                        <span class="truncate m3-body-medium">
                          {{ opt }}
                        </span>
                      </div>
                    </div>

                    <M3ButtonGroup class="shrink-0 max-w-full flex-wrap">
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
                    </M3ButtonGroup>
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
            <SettingsPanel
              @upload-folder="onUploadFolderFromSettings"
              @navigate-tab="(tab) => activeTab = tab"
              @replay-onboarding="openOnboardingWizard"
            />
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
            <DeveloperView
              :live-logs="activityLogs"
              @clear-logs="clearBackupHistory"
              @preview-onboarding="openOnboardingWizard"
            />
          </div>
        </div>
      </Transition>
    </section>

    <!-- Bottom Navigation Bar (M3 Expressive Style, strictly 5 destinations at compact width < 600px) -->
    <nav
      class="m3-bottom-nav flex min-[600px]:hidden h-16 w-full shrink-0 items-center justify-around bg-[var(--md-sys-color-surface-container)] px-1 select-none z-20"
      style="--wails-draggable: none"
      :aria-label="t('nav.ariaLabel')"
    >
      <button
        type="button"
        data-nav-tab="upload"
        class="m3-nav-rail-btn group relative flex flex-1 min-w-[48px] min-h-[48px] h-full flex-col items-center justify-center gap-0.5 cursor-pointer rounded-[var(--md-sys-shape-corner-medium)]"
        :class="{ 'is-selected': activeTab === 'upload' }"
        :title="t('nav.backup')"
        :aria-label="t('nav.backup')"
        :aria-current="activeTab === 'upload' ? 'page' : undefined"
        @click="activeTab = 'upload'"
      >
        <div
          class="m3-nav-pill flex items-center justify-center w-14 h-8 rounded-full"
          :class="activeTab === 'upload'
            ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
            : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)] group-hover:text-[var(--md-sys-color-on-surface)]'"
        >
          <M3Icon
            name="cloud_upload"
            :filled="activeTab === 'upload'"
            :size="22"
          />
        </div>
        <span
          class="m3-rail-label m3-grad-interactive truncate max-w-full px-1"
          :class="activeTab === 'upload' ? 'm3-label-medium-emphasized text-[var(--md-sys-color-on-surface)]' : 'text-[var(--md-sys-color-on-surface-variant)]'"
        >
          {{ t('nav.backup') }}
        </span>
      </button>

      <button
        type="button"
        data-nav-tab="folders"
        class="m3-nav-rail-btn group relative flex flex-1 min-w-[48px] min-h-[48px] h-full flex-col items-center justify-center gap-0.5 cursor-pointer rounded-[var(--md-sys-shape-corner-medium)]"
        :class="{ 'is-selected': activeTab === 'folders' }"
        :title="t('nav.folders')"
        :aria-label="t('nav.folders')"
        :aria-current="activeTab === 'folders' ? 'page' : undefined"
        @click="activeTab = 'folders'"
      >
        <div
          class="m3-nav-pill flex items-center justify-center w-14 h-8 rounded-full"
          :class="activeTab === 'folders'
            ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
            : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)] group-hover:text-[var(--md-sys-color-on-surface)]'"
        >
          <M3Icon
            name="folder"
            :filled="activeTab === 'folders'"
            :size="22"
          />
        </div>
        <span
          class="m3-rail-label m3-grad-interactive truncate max-w-full px-1"
          :class="activeTab === 'folders' ? 'm3-label-medium-emphasized text-[var(--md-sys-color-on-surface)]' : 'text-[var(--md-sys-color-on-surface-variant)]'"
        >
          {{ t('nav.folders') }}
        </span>
      </button>

      <button
        type="button"
        data-nav-tab="activity"
        class="m3-nav-rail-btn group relative flex flex-1 min-w-[48px] min-h-[48px] h-full flex-col items-center justify-center gap-0.5 cursor-pointer rounded-[var(--md-sys-shape-corner-medium)]"
        :class="{ 'is-selected': activeTab === 'activity' }"
        :title="t('nav.activity')"
        :aria-label="t('nav.activity')"
        :aria-current="activeTab === 'activity' ? 'page' : undefined"
        @click="activeTab = 'activity'"
      >
        <div
          class="m3-nav-pill relative flex items-center justify-center w-14 h-8 rounded-full"
          :class="activeTab === 'activity'
            ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
            : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)] group-hover:text-[var(--md-sys-color-on-surface)]'"
        >
          <M3Icon
            name="list_alt"
            :filled="activeTab === 'activity'"
            :size="22"
          />
          <span
            v-if="displayProblemCount > 0"
            class="absolute -top-0.5 right-2 flex min-w-4 h-4 px-1 items-center justify-center rounded-full bg-[var(--md-sys-color-error)] m3-badge-label text-[var(--md-sys-color-on-error)]"
          >
            {{ displayProblemCount > 9 ? '9+' : displayProblemCount }}
          </span>
        </div>
        <span
          class="m3-rail-label m3-grad-interactive truncate max-w-full px-1"
          :class="activeTab === 'activity' ? 'm3-label-medium-emphasized text-[var(--md-sys-color-on-surface)]' : 'text-[var(--md-sys-color-on-surface-variant)]'"
        >
          {{ t('nav.activity') }}
        </span>
      </button>

      <button
        type="button"
        data-nav-tab="accounts"
        class="m3-nav-rail-btn group relative flex flex-1 min-w-[48px] min-h-[48px] h-full flex-col items-center justify-center gap-0.5 cursor-pointer rounded-[var(--md-sys-shape-corner-medium)]"
        :class="{ 'is-selected': activeTab === 'accounts' }"
        :title="t('nav.accounts')"
        :aria-label="t('nav.accounts')"
        :aria-current="activeTab === 'accounts' ? 'page' : undefined"
        @click="activeTab = 'accounts'"
      >
        <div
          class="m3-nav-pill flex items-center justify-center w-14 h-8 rounded-full"
          :class="activeTab === 'accounts'
            ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
            : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)] group-hover:text-[var(--md-sys-color-on-surface)]'"
        >
          <M3Icon
            name="manage_accounts"
            :filled="activeTab === 'accounts'"
            :size="22"
          />
        </div>
        <span
          class="m3-rail-label m3-grad-interactive truncate max-w-full px-1"
          :class="activeTab === 'accounts' ? 'm3-label-medium-emphasized text-[var(--md-sys-color-on-surface)]' : 'text-[var(--md-sys-color-on-surface-variant)]'"
        >
          {{ t('nav.accounts') }}
        </span>
      </button>

      <button
        type="button"
        data-nav-tab="settings"
        class="m3-nav-rail-btn group relative flex flex-1 min-w-[48px] min-h-[48px] h-full flex-col items-center justify-center gap-0.5 cursor-pointer rounded-[var(--md-sys-shape-corner-medium)]"
        :class="{ 'is-selected': activeTab === 'settings' }"
        :title="t('nav.settings')"
        :aria-label="t('nav.settings')"
        :aria-current="activeTab === 'settings' ? 'page' : undefined"
        @click="activeTab = 'settings'"
      >
        <div
          class="m3-nav-pill flex items-center justify-center w-14 h-8 rounded-full"
          :class="activeTab === 'settings'
            ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
            : 'text-[var(--md-sys-color-on-surface-variant)] group-hover:bg-[var(--md-sys-color-surface-container-high)] group-hover:text-[var(--md-sys-color-on-surface)]'"
        >
          <M3Icon
            name="settings"
            :filled="activeTab === 'settings'"
            :size="22"
          />
        </div>
        <span
          class="m3-rail-label m3-grad-interactive truncate max-w-full px-1"
          :class="activeTab === 'settings' ? 'm3-label-medium-emphasized text-[var(--md-sys-color-on-surface)]' : 'text-[var(--md-sys-color-on-surface-variant)]'"
        >
          {{ t('nav.settings') }}
        </span>
      </button>
    </nav>

    <!-- Onboarding Setup Wizard -->
    <OnboardingWizard
      v-model="showOnboardingWizard"
      :accounts="displayOptions"
      :watched-folders="watchedFoldersList"
      :saver="preferencesState.saver"
      :use-quota="preferencesState.useQuota"
      :minimize-to-tray="preferencesState.minimizeToTray"
      :notify-on-complete="preferencesState.notifyOnComplete"
      @complete="handleOnboardingComplete"
      @open-sign-in="openAccountSetup"
      @pick-folder="handleOnboardingPickFolder"
      @update-quality="handleOnboardingUpdateQuality"
      @update-minimize-to-tray="handleOnboardingUpdateMinimizeToTray"
      @update-notify-on-complete="handleOnboardingUpdateNotifyOnComplete"
    />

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
          class="m3-dialog-wrapper fixed inset-0 z-50 grid place-items-center p-4 max-sm:p-0 select-none overflow-y-auto"
          style="--wails-draggable: none"
          @click.self="cancelAlbumUpload"
        >
          <div
            ref="albumDialogCardRef"
            tabindex="-1"
            class="m3-dialog-card m3-dialog-fullscreen-compact relative flex w-full max-w-[460px] max-sm:h-[100dvh] max-sm:max-h-[100dvh] max-sm:max-w-none max-sm:rounded-none flex-col rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container-high)] overflow-hidden outline-none focus-visible:outline-[3px] focus-visible:outline-[var(--md-sys-color-primary)]"
            role="dialog"
            aria-modal="true"
            aria-labelledby="album-dialog-title"
            aria-describedby="album-dialog-desc"
            @click.stop
          >
            <M3IconButton
              icon="close"
              variant="standard"
              size="s"
              class="absolute top-3 right-3 z-10"
              :aria-label="t('dialogs.album.cancel')"
              :title="t('dialogs.album.cancel')"
              @click="cancelAlbumUpload"
            />

            <!-- Scrollable Body -->
            <div class="m3-dialog-body flex flex-col gap-5 p-6 pb-4 flex-1 min-h-0 overflow-y-auto">
              <!-- M3E Centered Hero Icon + Headline -->
              <div class="flex flex-col items-center text-center gap-3 pt-1">
                <M3Shape
                  name="flower"
                  :size="56"
                  tone="primary"
                >
                  <M3Icon
                    name="folder_special"
                    :filled="true"
                    :size="26"
                  />
                </M3Shape>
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
                    class="inline-flex min-h-12 px-2 items-center gap-1.5 m3-label-large text-[var(--md-sys-color-primary)] hover:underline rounded-[var(--md-sys-shape-corner-small)] cursor-pointer"
                    @click="showAlbumKeyHelp = !showAlbumKeyHelp"
                  >
                    <M3Icon
                      name="help_outline"
                      :size="18"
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
                  class="flex flex-col gap-2 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] p-4 text-left mt-1"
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
                      label-bg="var(--md-sys-color-surface-container)"
                      :placeholder="t('dialogs.album.nicknamePlaceholder')"
                      variant="outlined"
                      leading-icon="label"
                      @keydown.enter="confirmAlbumUpload"
                    />
                  </div>
                </div>
              </div>

              <!-- Recent Albums Quick-select M3 Chips -->
              <div
                v-if="(albumTargetMode === 'custom' || albumNameOrKey) && recentAlbums.length > 0"
                class="flex w-full flex-col gap-1.5 text-left"
              >
                <span class="m3-label-large text-[var(--md-sys-color-on-surface-variant)] px-1">
                  {{ t('dialogs.album.recentAlbums') }}
                </span>
                <div class="flex flex-wrap gap-1.5 max-h-28 overflow-y-auto">
                  <M3Chip
                    v-for="recent in recentAlbums"
                    :key="recent"
                    variant="input"
                    :selected="albumNameOrKey === recent"
                    icon="folder"
                    :removable="true"
                    :label="albumNicknames[recent] || recent"
                    :aria-label="albumNicknames[recent] || recent"
                    @click="onSelectRecentAlbum(recent)"
                    @remove="removeRecentAlbum(recent)"
                  />
                </div>
              </div>
            </div>

            <!-- Standardized M3E Footer Chrome -->
            <div class="px-6 py-4 bg-[var(--md-sys-color-surface-container)] flex w-full items-center justify-end shrink-0">
              <M3ButtonGroup>
                <M3Button
                  variant="text"
                  size="s"
                  @click="cancelAlbumUpload"
                >
                  {{ t('dialogs.album.cancel') }}
                </M3Button>
                <M3Button
                  variant="filled"
                  size="s"
                  :disabled="albumTargetMode === 'custom' && !albumNameOrKey.trim()"
                  @click="confirmAlbumUpload"
                >
                  {{ pendingFiles.length > 0 ? t('dialogs.album.startBackup') : t('dialogs.album.confirm') }}
                </M3Button>
              </M3ButtonGroup>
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

    <WhatsNewModal
      v-model="showWhatsNewModal"
      :version="whatsNewVersion"
    />
  </main>
</template>

<style scoped>
.m3-rail-logo {
  transition: transform var(--md-sys-motion-spatial-slow),
              opacity var(--md-sys-motion-effects);
}

/* Collapsible Navigation Rail M3E Animations */
.m3-nav-rail {
  width: 96px;
  padding-inline: 8px;
  overflow-x: hidden;
  overflow-y: auto;
  scrollbar-width: none;
  transition:
    width var(--md-sys-motion-spatial),
    padding-inline var(--md-sys-motion-spatial);
}

.m3-nav-rail::-webkit-scrollbar {
  display: none;
}

.m3-nav-rail.is-expanded {
  width: 256px;
  padding-inline: 12px;
}

.m3-rail-header {
  height: 102px;
  transition: height var(--md-sys-motion-spatial);
}

.m3-nav-rail.is-expanded .m3-rail-header {
  height: 48px;
}

.m3-rail-brand {
  position: absolute;
  top: 0;
  left: 0;
  height: 48px;
  display: flex;
  align-items: center;
  transform: translateX(16px);
  transition: transform var(--md-sys-motion-spatial);
}

.m3-nav-rail.is-expanded .m3-rail-brand {
  transform: translateX(4px);
}

.m3-rail-brand-text {
  max-width: 0;
  margin-left: 0;
  opacity: 0;
  overflow: hidden;
  white-space: nowrap;
  transition:
    max-width var(--md-sys-motion-spatial),
    margin-left var(--md-sys-motion-spatial),
    opacity var(--md-sys-motion-effects-fast) 0ms;
}

.m3-nav-rail.is-expanded .m3-rail-brand-text {
  max-width: 110px;
  margin-left: 10px;
  opacity: 1;
  transition:
    max-width var(--md-sys-motion-spatial),
    margin-left var(--md-sys-motion-spatial),
    opacity var(--md-sys-motion-effects) 60ms;
}

.m3-rail-toggle {
  position: absolute;
  top: 0;
  left: 0;
  width: 48px;
  height: 48px;
  transform: translate(16px, 54px);
  transition:
    transform var(--md-sys-motion-spatial),
    background-color var(--md-sys-motion-effects-fast),
    color var(--md-sys-motion-effects-fast);
}

.m3-nav-rail.is-expanded .m3-rail-toggle {
  transform: translate(184px, 0);
}

.m3-nav-rail-btn {
  padding-block: 4px;
  overflow: visible;
  transition:
    padding-block var(--md-sys-motion-spatial),
    transform var(--md-sys-motion-spatial-fast);
}

.m3-nav-rail.is-expanded .m3-nav-rail-btn {
  padding-block: 0;
}

.m3-nav-indicator-anchor {
  width: auto;
}

.m3-nav-rail.is-expanded .m3-nav-indicator-anchor {
  width: 100%;
}

.m3-nav-indicator {
  position: relative;
  display: flex;
  align-items: center;
  justify-content: flex-start;
  overflow: hidden;
  width: 56px;
  height: 32px;
  padding-inline: 16px;
  border-radius: var(--md-sys-shape-corner-large);
  transition:
    width var(--md-sys-motion-spatial),
    height var(--md-sys-motion-spatial),
    border-radius var(--md-sys-motion-spatial),
    padding-inline var(--md-sys-motion-spatial),
    background-color var(--md-sys-motion-effects-fast),
    color var(--md-sys-motion-effects-fast);
}

.m3-nav-rail.is-expanded .m3-nav-indicator {
  width: 100%;
  height: 56px;
  padding-inline: 16px;
  border-radius: var(--md-sys-shape-corner-extra-large);
}

.m3-nav-rail-btn:hover:not(:disabled) .m3-nav-indicator::before {
  opacity: 0.08;
}

.m3-nav-rail-btn:active:not(:disabled) .m3-nav-indicator::before {
  opacity: 0.10;
}

.m3-nav-rail-btn.is-selected .m3-grad-interactive,
.m3-nav-rail-btn:hover:not(:disabled) .m3-grad-interactive {
  font-variation-settings: 'ROND' 85, 'GRAD' 60;
}

.m3-nav-expanded-label {
  white-space: nowrap;
  overflow: hidden;
  min-width: 0;
  max-width: 0;
  margin-left: 0;
  opacity: 0;
  transition:
    max-width var(--md-sys-motion-spatial),
    margin-left var(--md-sys-motion-spatial),
    opacity var(--md-sys-motion-effects-fast) 0ms;
}

.m3-nav-rail.is-expanded .m3-nav-expanded-label {
  max-width: 150px;
  margin-left: 12px;
  opacity: 1;
  transition:
    max-width var(--md-sys-motion-spatial),
    margin-left var(--md-sys-motion-spatial),
    opacity var(--md-sys-motion-effects) 80ms;
}

.m3-nav-badge-collapsed {
  opacity: 1;
  transition: opacity var(--md-sys-motion-effects-fast);
}

.m3-nav-rail.is-expanded .m3-nav-badge-collapsed {
  opacity: 0;
  pointer-events: none;
}

.m3-nav-badge-expanded {
  max-width: 0;
  min-width: 0;
  padding-inline: 0;
  margin-left: 0;
  opacity: 0;
  pointer-events: none;
  transition:
    max-width var(--md-sys-motion-spatial),
    min-width var(--md-sys-motion-spatial),
    padding-inline var(--md-sys-motion-spatial),
    margin-left var(--md-sys-motion-spatial),
    opacity var(--md-sys-motion-effects-fast);
}

.m3-nav-rail.is-expanded .m3-nav-badge-expanded {
  max-width: 36px;
  min-width: 20px;
  padding-inline: 6px;
  margin-left: auto;
  opacity: 1;
}

.m3-nav-collapsed-label {
  display: flex;
  justify-content: center;
  align-items: center;
  width: 100%;
  overflow: hidden;
  max-height: 0;
  margin-top: 0;
  opacity: 0;
  pointer-events: none;
  transition:
    max-height var(--md-sys-motion-spatial-fast) 0ms,
    margin-top var(--md-sys-motion-spatial-fast) 0ms,
    opacity var(--md-sys-motion-effects-fast) 0ms;
}

.m3-nav-collapsed-label.is-visible {
  max-height: 20px;
  margin-top: 2px;
  opacity: 1;
  transition:
    max-height var(--md-sys-motion-spatial-fast) 120ms,
    margin-top var(--md-sys-motion-spatial-fast) 120ms,
    opacity var(--md-sys-motion-effects-fast) 120ms;
}

.m3-nav-pill {
  transition: transform var(--md-sys-motion-spatial-fast),
              border-radius var(--md-sys-motion-spatial-fast),
              background-color var(--md-sys-motion-effects-fast),
              color var(--md-sys-motion-effects-fast);
}

.m3-avatar-trigger {
  transition: transform var(--md-sys-motion-spatial-fast),
              background-color var(--md-sys-motion-effects-fast),
              box-shadow var(--md-sys-motion-effects-fast);
}

.m3-rail-account-trigger {
  width: 48px;
  min-height: 48px;
  padding: 6px;
  border-radius: 24px;
  overflow: hidden;
  transition:
    width var(--md-sys-motion-spatial),
    min-height var(--md-sys-motion-spatial),
    padding var(--md-sys-motion-spatial),
    border-radius var(--md-sys-motion-spatial),
    transform var(--md-sys-motion-spatial-fast),
    background-color var(--md-sys-motion-effects-fast),
    box-shadow var(--md-sys-motion-effects-fast);
}

.m3-nav-rail.is-expanded .m3-rail-account-trigger {
  width: 100%;
  min-height: 56px;
  padding: 8px 10px;
  border-radius: var(--md-sys-shape-corner-large);
}

.m3-account-chip-text {
  max-width: 0;
  margin-left: 0;
  opacity: 0;
  flex: 0 1 auto;
  transition:
    max-width var(--md-sys-motion-spatial),
    margin-left var(--md-sys-motion-spatial),
    opacity var(--md-sys-motion-effects);
}

.m3-nav-rail.is-expanded .m3-account-chip-text {
  max-width: 170px;
  margin-left: 8px;
  opacity: 1;
  flex: 1 1 auto;
}

.m3-account-chip-chevron {
  max-width: 0;
  margin-left: 0;
  opacity: 0;
  transition:
    max-width var(--md-sys-motion-spatial),
    margin-left var(--md-sys-motion-spatial),
    opacity var(--md-sys-motion-effects);
}

.m3-nav-rail.is-expanded .m3-account-chip-chevron {
  max-width: 24px;
  margin-left: 4px;
  opacity: 1;
}

/* Upload Tab Container Queries */
.m3-upload-container {
  container-type: inline-size;
  container-name: upload-shell;
}

.m3-upload-grid {
  display: flex;
  flex-direction: column;
  gap: 1.5rem;
}

@container upload-shell (min-width: 840px) {
  .m3-upload-grid {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 320px;
    align-items: start;
  }
}

@container upload-shell (min-width: 960px) {
  .m3-upload-grid {
    grid-template-columns: minmax(0, 1fr) 340px;
  }
}

@container upload-shell (max-width: 470px) {
  .m3-drop-zone-card {
    padding-inline: 1.25rem;
  }
}

.m3-drop-zone-card {
  container-type: inline-size;
  container-name: drop-card;
}

@container drop-card (max-width: 470px) {
  .m3-drop-zone-actions {
    padding-inline: 0;
  }

  .m3-drop-zone-card .m3-upload-btn-group.m3e-button-group--connected {
    display: flex;
    flex-direction: column;
    width: 100%;
    max-width: 280px;
  }

  .m3-drop-zone-card .m3-upload-btn-group.m3e-button-group--connected :deep(.m3e-btn) {
    width: 100%;
    flex: 0 0 auto;
  }

  .m3-drop-zone-card .m3-upload-btn-group.m3e-button-group--connected :deep(.m3e-btn:hover:not(:disabled)),
  .m3-drop-zone-card .m3-upload-btn-group.m3e-button-group--connected :deep(.m3e-btn:active:not(:disabled)),
  .m3-drop-zone-card .m3-upload-btn-group.m3e-button-group--connected :deep(.m3e-btn--pressed:not(:disabled)) {
    flex-grow: 0;
  }

  .m3-drop-zone-card .m3-upload-btn-group.m3e-button-group--connected :deep(.m3e-btn:first-child) {
    border-radius: 28px 28px 8px 8px;
  }

  .m3-drop-zone-card .m3-upload-btn-group.m3e-button-group--connected :deep(.m3e-btn:last-child) {
    border-radius: 8px 8px 28px 28px;
  }

  .m3-drop-zone-card .m3-upload-btn-group.m3e-button-group--connected :deep(.m3e-btn:first-child:active:not(:disabled)),
  .m3-drop-zone-card .m3-upload-btn-group.m3e-button-group--connected :deep(.m3e-btn--pressed:first-child:not(:disabled)) {
    border-radius: 28px 28px 12px 12px;
  }

  .m3-drop-zone-card .m3-upload-btn-group.m3e-button-group--connected :deep(.m3e-btn:last-child:active:not(:disabled)),
  .m3-drop-zone-card .m3-upload-btn-group.m3e-button-group--connected :deep(.m3e-btn--pressed:last-child:not(:disabled)) {
    border-radius: 12px 12px 28px 28px;
  }
}

/* Accounts Tab Container Queries */
.m3-accounts-container {
  container-type: inline-size;
  container-name: accounts-shell;
}

.m3-accounts-grid {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
}

@container accounts-shell (min-width: 920px) {
  .m3-accounts-grid {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
}

.m3-active-account-card {
  container-type: inline-size;
  container-name: active-account;
}

.m3-active-account-body {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 1rem;
}

@container active-account (min-width: 600px) {
  .m3-active-account-body {
    flex-direction: row;
    align-items: center;
    justify-content: space-between;
    gap: 1rem;
  }
}

.m3-avatar-overlay {
  transition: opacity var(--md-sys-motion-effects-fast);
}

.m3-surface-transition {
  transition: background-color var(--md-sys-motion-effects-fast),
              color var(--md-sys-motion-effects-fast);
}

@media (prefers-reduced-motion: reduce) {
  .m3-nav-rail,
  .m3-rail-header,
  .m3-rail-brand,
  .m3-rail-brand-text,
  .m3-rail-toggle,
  .m3-nav-indicator,
  .m3-nav-expanded-label,
  .m3-nav-collapsed-label,
  .m3-nav-badge-collapsed,
  .m3-nav-badge-expanded,
  .m3-rail-account-trigger,
  .m3-account-chip-text,
  .m3-account-chip-chevron {
    transition:
      opacity var(--md-sys-motion-effects-fast),
      background-color var(--md-sys-motion-effects-fast),
      color var(--md-sys-motion-effects-fast),
      box-shadow var(--md-sys-motion-effects-fast) !important;
    transition-delay: 0ms !important;
  }

  .m3-rail-logo,
  .m3-nav-rail-btn,
  .m3-nav-pill,
  .m3-avatar-trigger {
    transition:
      opacity var(--md-sys-motion-effects-fast),
      background-color var(--md-sys-motion-effects-fast),
      color var(--md-sys-motion-effects-fast) !important;
    transform: none !important;
  }
}
</style>
