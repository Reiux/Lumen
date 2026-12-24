<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { toast } from 'vue-sonner'
import { Events } from '@wailsio/runtime'
import { ConfigManager } from '../bindings/app/core'
import type { LogEntry } from '../bindings/app/core/models'
import type { BackupHistoryItem, BackupRunSummary } from './types/history'
import { formatErrorMessage } from './utils/statusTranslation'
import { mockState } from './utils/mockMode'
import M3Button from './components/ui/M3Button.vue'
import M3ButtonGroup from './components/ui/M3ButtonGroup.vue'
import M3Chip from './components/ui/M3Chip.vue'
import M3Icon from './components/ui/M3Icon.vue'
import M3IconButton from './components/ui/M3IconButton.vue'
import M3LoadingIndicator from './components/ui/M3LoadingIndicator.vue'
import M3SearchBar from './components/ui/M3SearchBar.vue'
import M3Shape from './components/ui/M3Shape.vue'

export type HistoryStatusFilter = 'ALL' | 'UPLOADED' | 'SKIPPED' | 'FAILED'

interface Props {
  sessionProcessedCount?: number
  sessionSkippedCount?: number
}

const props = withDefaults(defineProps<Props>(), {
  sessionProcessedCount: 0,
  sessionSkippedCount: 0,
})

const emit = defineEmits<{
  (e: 'problem-count-changed', count: number): void
  (e: 'retry-started'): void
  (e: 'history-cleared'): void
}>()

const { t } = useI18n()

const RUNS_PAGE_SIZE = 20
const ITEMS_PAGE_SIZE = 100

const runs = ref<BackupRunSummary[]>([])
const totalRuns = ref(0)
const totalUploadedAllTime = ref(0)
const totalSkippedAllTime = ref(0)
const problems = ref<LogEntry[]>([])

const searchQuery = ref('')
const debouncedSearch = ref('')
const statusFilter = ref<HistoryStatusFilter>('ALL')

const isLoadingRuns = ref(false)
const isLoadingMoreRuns = ref(false)
const selectedRunId = ref<string | null>(null)
const runItems = ref<BackupHistoryItem[]>([])
const runItemsTotal = ref(0)
const isLoadingItems = ref(false)
const isLoadingMoreItems = ref(false)

const retryingRunId = ref<string | null>(null)
const retryingPath = ref<string | null>(null)
const deletingRunId = ref<string | null>(null)

let searchDebounceTimer: ReturnType<typeof setTimeout> | null = null
let runsSeq = 0
let itemsSeq = 0
let problemsSeq = 0
let isUnmounted = false
const eventUnlisteners: Array<() => void> = []

const hasActiveFilters = computed(() => {
  return Boolean(debouncedSearch.value.trim()) || statusFilter.value !== 'ALL'
})

const displayProblemCount = computed(() => problems.value.length)

const displaySessionProcessed = computed(() => {
  if (mockState.enabled && props.sessionProcessedCount === 0 && totalUploadedAllTime.value > 0) {
    return totalUploadedAllTime.value
  }
  return props.sessionProcessedCount
})

const displaySessionSkipped = computed(() => {
  if (mockState.enabled && props.sessionSkippedCount === 0 && totalSkippedAllTime.value > 0) {
    return totalSkippedAllTime.value
  }
  return props.sessionSkippedCount
})

const statusFilterOptions = computed<Array<{ id: HistoryStatusFilter; label: string; icon: string }>>(() => [
  { id: 'ALL', label: t('activity.filterAll'), icon: 'filter_list' },
  { id: 'UPLOADED', label: t('activity.filterUploaded'), icon: 'cloud_done' },
  { id: 'SKIPPED', label: t('activity.filterSkipped'), icon: 'skip_next' },
  { id: 'FAILED', label: t('activity.filterFailed'), icon: 'error' },
])

watch(problems, (next) => {
  emit('problem-count-changed', next.length)
}, { deep: true })

watch(searchQuery, (val) => {
  if (searchDebounceTimer) {
    clearTimeout(searchDebounceTimer)
  }
  searchDebounceTimer = setTimeout(() => {
    searchDebounceTimer = null
    debouncedSearch.value = val.trim()
  }, 200)
})

watch([debouncedSearch, statusFilter], async () => {
  await loadRuns(false)
  if (selectedRunId.value) {
    await loadRunItems(selectedRunId.value, false)
  }
})

watch(() => mockState.enabled, async () => {
  await refreshAll()
})

function clearSearch() {
  if (searchDebounceTimer) {
    clearTimeout(searchDebounceTimer)
    searchDebounceTimer = null
  }
  searchQuery.value = ''
  debouncedSearch.value = ''
}

function setStatusFilter(filter: HistoryStatusFilter) {
  if (statusFilter.value === filter) return
  statusFilter.value = filter
}

async function loadProblems() {
  const seq = ++problemsSeq
  try {
    const res = await ConfigManager.GetProblemLogs()
    if (isUnmounted || seq !== problemsSeq) return
    problems.value = Array.isArray(res) ? res : []
    emit('problem-count-changed', problems.value.length)
  } catch (err) {
    console.debug('Failed to load problem logs:', err)
  }
}

async function loadRuns(append = false) {
  const seq = ++runsSeq
  if (append) {
    isLoadingMoreRuns.value = true
  } else {
    isLoadingRuns.value = true
  }

  try {
    const offset = append ? runs.value.length : 0
    const res = await ConfigManager.GetBackupHistory({
      limit: RUNS_PAGE_SIZE,
      offset,
      search: debouncedSearch.value || undefined,
      statusFilter: statusFilter.value,
    })
    if (isUnmounted || seq !== runsSeq) return
    const nextRuns = Array.isArray(res?.runs) ? res.runs : []
    if (append) {
      runs.value = [...runs.value, ...nextRuns]
    } else {
      runs.value = nextRuns
    }
    totalRuns.value = res?.totalRuns ?? runs.value.length
    totalUploadedAllTime.value = res?.totalUploaded ?? 0
    totalSkippedAllTime.value = res?.totalSkipped ?? 0

    if (selectedRunId.value && !runs.value.some((r) => r.id === selectedRunId.value)) {
      selectedRunId.value = null
      runItems.value = []
      runItemsTotal.value = 0
    }
  } catch (err) {
    console.debug('Failed to load backup history:', err)
  } finally {
    if (!isUnmounted && seq === runsSeq) {
      isLoadingRuns.value = false
      isLoadingMoreRuns.value = false
    }
  }
}

async function loadRunItems(runId: string, append = false) {
  const seq = ++itemsSeq
  if (append) {
    isLoadingMoreItems.value = true
  } else {
    isLoadingItems.value = true
  }

  try {
    const offset = append ? runItems.value.length : 0
    const res = await ConfigManager.GetBackupRunItems(runId, {
      statusFilter: statusFilter.value,
      search: debouncedSearch.value || undefined,
      limit: ITEMS_PAGE_SIZE,
      offset,
    })
    if (isUnmounted || seq !== itemsSeq || selectedRunId.value !== runId) return
    const nextItems = Array.isArray(res?.items) ? res.items : []
    if (append) {
      runItems.value = [...runItems.value, ...nextItems]
    } else {
      runItems.value = nextItems
    }
    runItemsTotal.value = res?.totalItems ?? runItems.value.length
  } catch (err) {
    console.debug('Failed to load run items:', err)
  } finally {
    if (!isUnmounted && seq === itemsSeq) {
      isLoadingItems.value = false
      isLoadingMoreItems.value = false
    }
  }
}

async function toggleRunExpand(runId: string) {
  if (selectedRunId.value === runId) {
    selectedRunId.value = null
    runItems.value = []
    runItemsTotal.value = 0
    return
  }
  selectedRunId.value = runId
  runItems.value = []
  runItemsTotal.value = 0
  await loadRunItems(runId, false)
}

async function loadMoreRuns() {
  if (isLoadingMoreRuns.value || runs.value.length >= totalRuns.value) return
  await loadRuns(true)
}

async function loadMoreItems() {
  if (!selectedRunId.value || isLoadingMoreItems.value || runItems.value.length >= runItemsTotal.value) return
  await loadRunItems(selectedRunId.value, true)
}

async function refreshAll() {
  await Promise.all([
    loadProblems(),
    loadRuns(false),
    selectedRunId.value ? loadRunItems(selectedRunId.value, false) : Promise.resolve(),
  ])
}

async function clearProblems() {
  try {
    await ConfigManager.ClearProblemLogs()
    problems.value = []
    emit('problem-count-changed', 0)
  } catch (err) {
    console.warn('Failed to clear problems:', err)
    toast.error(t('settings.saveFailed'))
  }
}

async function clearBackupHistory() {
  try {
    await ConfigManager.ClearBackupHistory()
    runs.value = []
    totalRuns.value = 0
    totalUploadedAllTime.value = 0
    totalSkippedAllTime.value = 0
    selectedRunId.value = null
    runItems.value = []
    runItemsTotal.value = 0
    problems.value = []
    emit('problem-count-changed', 0)
    emit('history-cleared')
  } catch (err) {
    console.warn('Failed to clear backup history:', err)
    toast.error(t('activity.toastClearHistoryFailed'), {
      description: err instanceof Error ? err.message : String(err),
    })
  }
}

async function handleDeleteRun(runId: string) {
  if (deletingRunId.value) return
  deletingRunId.value = runId
  try {
    await ConfigManager.DeleteBackupRun(runId)
    if (selectedRunId.value === runId) {
      selectedRunId.value = null
      runItems.value = []
      runItemsTotal.value = 0
    }
    await Promise.all([loadRuns(false), loadProblems()])
  } catch (err) {
    console.warn('Failed to delete backup run:', err)
    toast.error(t('activity.toastDeleteRunFailed'), {
      description: err instanceof Error ? err.message : String(err),
    })
  } finally {
    deletingRunId.value = null
  }
}

async function handleRetryRun(runId: string) {
  if (retryingRunId.value) return
  retryingRunId.value = runId
  try {
    const count = await ConfigManager.RetryRunFailures(runId)
    toast.success(t('activity.toastRetryStarted', { count: count || 1 }, count || 1))
    emit('retry-started')
  } catch (err) {
    console.warn('Failed to retry run failures:', err)
    toast.error(t('activity.toastRetryFailed'), {
      description: err instanceof Error ? err.message : String(err),
    })
  } finally {
    retryingRunId.value = null
  }
}

function resolveProblemAccount(prob: LogEntry): string {
  const direct = prob.accountEmail?.trim()
  if (direct) return direct
  if (!prob.runId) return ''
  return runs.value.find((r) => r.id === prob.runId)?.accountEmail?.trim() || ''
}

async function handleRetryProblem(prob: LogEntry) {
  if (!prob.filePath || retryingPath.value) return
  const accountEmail = resolveProblemAccount(prob)
  if (!accountEmail) {
    toast.warning(t('activity.retryMissingAccount'))
    return
  }
  await handleRetryItem(prob.filePath, prob.fileName, accountEmail)
}

async function handleRetryItem(filePath: string, displayName?: string, accountEmail?: string) {
  if (!filePath || retryingPath.value) return
  retryingPath.value = filePath
  try {
    await ConfigManager.RetryHistoryItem(filePath, accountEmail)
    toast.success(t('activity.toastRetryItemStarted', { name: displayName || basenameFromPath(filePath) }))
    emit('retry-started')
  } catch (err) {
    console.warn('Failed to retry history item:', err)
    toast.error(t('activity.toastRetryFailed'), {
      description: err instanceof Error ? err.message : String(err),
    })
  } finally {
    retryingPath.value = null
  }
}

async function handleRevealInFolder(filePath: string) {
  if (!filePath) return
  try {
    await ConfigManager.RevealInFolder(filePath)
  } catch (err) {
    console.warn('Failed to reveal in folder:', err)
    toast.error(t('activity.toastRevealFailed'), {
      description: err instanceof Error ? err.message : String(err),
    })
  }
}

function basenameFromPath(filePath: string): string {
  const parts = filePath.replace(/\\/g, '/').split('/')
  return parts[parts.length - 1] || filePath
}

function formatSourceLabel(source: string): string {
  switch ((source || '').toLowerCase()) {
    case 'watched':
      return t('activity.sourceWatched')
    case 'retry':
      return t('activity.sourceRetry')
    case 'cli':
      return t('activity.sourceCli')
    default:
      return t('activity.sourceManual')
  }
}

function formatRunTitle(run: BackupRunSummary): string {
  if (mockState.enabled) {
    if (run.albumName === 'Camera Roll 2026') return t('activity.mock.batchCameraRoll')
    if (run.albumName === 'Family Vacation') return t('activity.mock.batchVacation')
  }
  if (run.albumName && run.albumName.trim()) return run.albumName.trim()
  return formatSourceLabel(run.source)
}

function formatRunTimestamp(run: BackupRunSummary): string {
  const ms = run.finishedAtMs || run.startedAtMs
  if (!ms) {
    return run.startedAt ? new Date(run.startedAt).toLocaleString() : ''
  }
  const diffMs = Date.now() - ms
  if (diffMs < 60_000) return t('activity.justNow')
  if (diffMs < 3_600_000) return t('activity.minutesAgo', { count: Math.max(1, Math.floor(diffMs / 60_000)) })
  if (diffMs < 86_400_000) return t('activity.hoursAgo', { count: Math.max(1, Math.floor(diffMs / 3_600_000)) })
  if (diffMs < 7 * 86_400_000) return t('activity.daysAgo', { count: Math.max(1, Math.floor(diffMs / 86_400_000)) })
  return new Date(ms).toLocaleDateString()
}

function formatDuration(durationMs: number): string {
  if (!durationMs || durationMs <= 0) return '--'
  const secs = Math.max(1, Math.round(durationMs / 1000))
  if (secs < 60) return `${secs}s`
  const mins = Math.floor(secs / 60)
  const rem = secs % 60
  return rem > 0 ? `${mins}m ${rem}s` : `${mins}m`
}

function formatBytes(bytes?: number): string {
  if (!bytes || bytes <= 0) return '0 B'
  if (bytes < 1024) return `${bytes} B`
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GB`
}

function formatRunStatusLabel(run: BackupRunSummary): string {
  const st = (run.status || '').toUpperCase()
  if (st === 'RUNNING') return t('activity.statusRunning')
  if (st === 'DRY_RUN') return t('activity.statusDryRun')
  if (st === 'CANCELLED') return t('activity.statusCancelled')
  if (st === 'FAILED') return t('activity.statusFailed')
  if (st === 'PARTIAL' || run.failedCount > 0) {
    return run.failedCount > 0
      ? t('activity.failedCount', { count: run.failedCount })
      : t('activity.statusPartial')
  }
  return t('activity.allCompleted')
}

function runStatusPillClass(run: BackupRunSummary): string {
  const st = (run.status || '').toUpperCase()
  if (st === 'FAILED' || (st === 'PARTIAL' && run.uploadedCount === 0)) {
    return 'bg-[var(--md-sys-color-error-container)] text-[var(--md-sys-color-on-error-container)]'
  }
  if (st === 'PARTIAL' || run.failedCount > 0 || st === 'CANCELLED') {
    return 'bg-[var(--md-sys-color-warning-container)] text-[var(--md-sys-color-on-warning-container)]'
  }
  if (st === 'RUNNING' || st === 'DRY_RUN') {
    return 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
  }
  return 'bg-[var(--md-sys-color-success-container)] text-[var(--md-sys-color-on-success-container)]'
}

function formatReasonCode(code?: string): string {
  if (!code) return ''
  const normalized = code.replace(/[_-]+/g, ' ').trim().toLowerCase()
  if (!normalized) return ''
  return normalized.charAt(0).toUpperCase() + normalized.slice(1)
}

function formatProblemMessage(prob: LogEntry): string {
  if (mockState.enabled) {
    if (prob.reasonCode === 'FILE_UNREADABLE' || prob.userMessage?.includes('codec header')) {
      return t('activity.mock.problem1Message')
    }
    if (prob.reasonCode === 'RATE_LIMITED' || prob.userMessage?.includes('quota exceeded')) {
      return t('activity.mock.problem2Message')
    }
    if (prob.reasonCode === 'NETWORK_TIMEOUT' || prob.userMessage?.includes('locked by') || prob.userMessage?.includes('os error 11')) {
      return t('activity.mock.problem3Message')
    }
  }
  if (prob.userMessage) {
    return formatErrorMessage(prob.userMessage, t)
  }
  return t('activity.issueRecorded')
}

function formatProblemAction(prob: LogEntry): string {
  if (mockState.enabled) {
    if (prob.reasonCode === 'FILE_UNREADABLE' || prob.suggestedAction?.includes('RAW file')) {
      return t('activity.mock.problem1Action')
    }
    if (prob.reasonCode === 'RATE_LIMITED' || prob.suggestedAction?.includes('Storage Saver')) {
      return t('activity.mock.problem2Action')
    }
    if (prob.reasonCode === 'NETWORK_TIMEOUT' || prob.suggestedAction?.includes('Close other applications')) {
      return t('activity.mock.problem3Action')
    }
  }
  return prob.suggestedAction || ''
}

onMounted(async () => {
  await refreshAll()
  if (isUnmounted) return

  eventUnlisteners.push(
    Events.On('history:updated', () => {
      void refreshAll()
    }),
    Events.On('log:entry', (event: { data: LogEntry }) => {
      const entry = event?.data
      if (!entry) return
      if (entry.level === 'WARN' || entry.level === 'ERROR') {
        const exists = problems.value.some((p) => p.id === entry.id)
        if (!exists) {
          problems.value = [entry, ...problems.value]
        }
      }
    }),
  )
})

onUnmounted(() => {
  isUnmounted = true
  if (searchDebounceTimer) {
    clearTimeout(searchDebounceTimer)
    searchDebounceTimer = null
  }
  for (const unlisten of eventUnlisteners) {
    unlisten()
  }
  eventUnlisteners.length = 0
})

defineExpose({
  refreshAll,
})
</script>

<template>
  <div class="m3-activity-shell w-full max-w-[1400px] mx-auto flex flex-col gap-6 pb-12">
    <!-- Header -->
    <div class="flex items-center gap-4">
      <M3Shape
        name="sunny"
        hover-name="very-sunny"
        :size="48"
        tone="primary"
      >
        <M3Icon
          name="history"
          :size="24"
          :filled="true"
        />
      </M3Shape>
      <div class="flex flex-col gap-0.5 min-w-0">
        <h1 class="m3-headline-large-emphasized text-[var(--md-sys-color-on-surface)]">
          {{ t('activity.title') }}
        </h1>
        <p class="m3-body-medium">
          {{ t('activity.subtitle') }}
        </p>
      </div>
    </div>

    <!-- Expressive Hero KPI Stat Cards (Uploaded, Skipped, Problems) -->
    <div class="m3-activity-kpis">
      <!-- Uploaded KPI (Primary Container) -->
      <div class="m3-stat-card-1 flex items-center gap-4 rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-primary-container)] p-5 text-[var(--md-sys-color-on-primary-container)]">
        <M3Shape
          name="6-sided-cookie"
          hover-name="very-sunny"
          :size="52"
          tone="custom"
          color="color-mix(in srgb, currentColor 14%, transparent)"
          content-color="var(--md-sys-color-on-primary-container)"
        >
          <M3Icon
            name="cloud_done"
            :filled="true"
            :size="24"
          />
        </M3Shape>
        <div class="flex flex-col min-w-0 gap-0.5">
          <span class="m3-display tabular-nums leading-none">
            {{ totalUploadedAllTime }}
          </span>
          <span class="m3-title-small-emphasized leading-tight">
            {{ t('activity.filterUploaded') }}
          </span>
          <div class="flex flex-col m3-body-small opacity-85 leading-snug">
            <span>{{ t('activity.totalUploaded') }} {{ t('activity.filesCount', { count: totalUploadedAllTime }) }}</span>
            <span>{{ t('activity.processedThisSession') }} {{ displaySessionProcessed }}</span>
          </div>
        </div>
      </div>

      <!-- Skipped / Deduplicated KPI (Tertiary Container) -->
      <div class="m3-stat-card-2 flex items-center gap-4 rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-tertiary-container)] p-5 text-[var(--md-sys-color-on-tertiary-container)]">
        <M3Shape
          name="puffy-diamond"
          hover-name="4-leaf-clover"
          :size="52"
          tone="custom"
          color="color-mix(in srgb, currentColor 14%, transparent)"
          content-color="var(--md-sys-color-on-tertiary-container)"
        >
          <M3Icon
            name="fingerprint"
            :filled="true"
            :size="24"
          />
        </M3Shape>
        <div class="flex flex-col min-w-0 gap-0.5">
          <span class="m3-display tabular-nums leading-none">
            {{ totalSkippedAllTime }}
          </span>
          <span class="m3-title-small-emphasized leading-tight">
            {{ t('activity.filterSkipped') }}
          </span>
          <div class="flex flex-col m3-body-small opacity-85 leading-snug">
            <span>{{ t('activity.totalSkipped') }} {{ t('activity.filesCount', { count: totalSkippedAllTime }) }}</span>
            <span>{{ t('activity.skippedDuplicates') }} {{ displaySessionSkipped }}</span>
          </div>
        </div>
      </div>

      <!-- Problems KPI (Error Container when > 0, Secondary Container when 0) -->
      <div
        class="m3-stat-card-2 flex items-center gap-4 rounded-[var(--md-sys-shape-corner-extra-large)] p-5"
        :class="displayProblemCount > 0
          ? 'bg-[var(--md-sys-color-error-container)] text-[var(--md-sys-color-on-error-container)]'
          : 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'"
      >
        <M3Shape
          :name="displayProblemCount > 0 ? 'soft-boom' : '4-leaf-clover'"
          :size="52"
          tone="custom"
          color="color-mix(in srgb, currentColor 14%, transparent)"
          :content-color="displayProblemCount > 0 ? 'var(--md-sys-color-on-error-container)' : 'var(--md-sys-color-on-secondary-container)'"
        >
          <M3Icon
            :name="displayProblemCount > 0 ? 'report_problem' : 'verified'"
            :filled="true"
            :size="24"
          />
        </M3Shape>
        <div class="flex flex-col min-w-0 gap-0.5">
          <span class="m3-display tabular-nums leading-none">
            {{ displayProblemCount }}
          </span>
          <span class="m3-title-small-emphasized leading-tight">
            {{ t('activity.problems') }}
          </span>
          <span class="m3-body-small opacity-85 leading-snug">
            {{ displayProblemCount > 0 ? (displayProblemCount === 1 ? t('activity.oneProblemFound') : t('activity.problemsFound', { count: displayProblemCount })) : t('activity.noProblemsFound') }}
          </span>
        </div>
      </div>
    </div>

    <!-- 2-column grid on activity-shell >=820px -->
    <div class="m3-activity-grid items-start">
      <!-- Column 1: Health status, counters, problems -->
      <div class="m3-activity-col flex flex-col gap-6 min-w-0">
        <!-- Health Status Banner (solid tonal container + paired on-*-container text) -->
        <div
          class="flex items-center justify-between gap-4 rounded-[var(--md-sys-shape-corner-extra-large)] p-5"
          :class="displayProblemCount > 0
            ? 'bg-[var(--md-sys-color-error-container)] text-[var(--md-sys-color-on-error-container)]'
            : 'bg-[var(--md-sys-color-success-container)] text-[var(--md-sys-color-on-success-container)]'"
        >
          <div class="flex items-center gap-3.5 min-w-0">
            <div
              class="flex size-11 shrink-0 items-center justify-center rounded-[var(--md-sys-shape-corner-small)]"
              :class="displayProblemCount > 0
                ? 'bg-[var(--md-sys-color-error)] text-[var(--md-sys-color-on-error)]'
                : 'bg-[var(--md-sys-color-success)] text-[var(--md-sys-color-on-success)]'"
            >
              <M3Icon
                :name="displayProblemCount > 0 ? 'warning' : 'check_circle'"
                :size="24"
              />
            </div>
            <div class="flex flex-col min-w-0">
              <span class="m3-title-medium">
                {{ displayProblemCount > 0 ? (displayProblemCount === 1 ? t('activity.oneProblemFound') : t('activity.problemsFound', { count: displayProblemCount })) : t('activity.noProblemsFound') }}
              </span>
              <span
                class="m3-body-medium"
                :class="displayProblemCount > 0
                  ? '!text-[var(--md-sys-color-on-error-container)]'
                  : '!text-[var(--md-sys-color-on-success-container)]'"
              >
                {{ displayProblemCount > 0 ? t('activity.reviewIssues') : t('activity.allRunning') }}
              </span>
            </div>
          </div>
        </div>

        <!-- Summary Counters -->
        <!-- Problems -->
        <div class="flex flex-col gap-3 rounded-[var(--md-sys-shape-corner-extra-large-increased)] bg-[var(--md-sys-color-surface-container)] p-5">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div class="flex items-center gap-2 text-[var(--md-sys-color-error)] min-w-0">
              <M3Icon
                name="report_problem"
                :size="20"
                class="shrink-0"
              />
              <h2 class="m3-headline-small-emphasized text-[var(--md-sys-color-on-surface)]">
                {{ t('activity.problems') }}
              </h2>
            </div>
            <div class="flex items-center gap-2 shrink-0">
              <span class="m3-body-medium whitespace-nowrap">
                {{ t('activity.problemsCount', { count: problems.length }) }}
              </span>
              <M3Button
                v-if="problems.length > 0"
                variant="text"
                size="xs"
                destructive
                @click="clearProblems"
              >
                <span>{{ t('activity.clear') }}</span>
              </M3Button>
            </div>
          </div>

          <div class="flex flex-col gap-1 mt-1">
            <div
              v-for="prob in problems"
              :key="prob.id"
              class="flex flex-col gap-2.5 rounded-[var(--md-sys-shape-corner-extra-small)] first:rounded-t-[var(--md-sys-shape-corner-medium)] last:rounded-b-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container-high)] p-4"
            >
              <div class="flex flex-wrap items-center justify-between gap-2">
                <div class="flex flex-wrap items-center gap-2 min-w-0 flex-1">
                  <span class="rounded-full bg-[var(--md-sys-color-error-container)] px-2.5 py-0.5 m3-label-small text-[var(--md-sys-color-on-error-container)] shrink-0">
                    {{ formatReasonCode(prob.reasonCode || prob.level) }}
                  </span>
                  <span
                    class="m3-title-medium text-[var(--md-sys-color-on-surface)] truncate min-w-0"
                    :title="prob.filePath || prob.fileName || prob.category"
                  >
                    {{ prob.fileName || prob.category || t('activity.notice') }}
                  </span>
                  <span
                    v-if="prob.accountEmail"
                    class="inline-flex items-center rounded-full bg-[var(--md-sys-color-surface-container-highest)] px-2.5 py-0.5 m3-label-small text-[var(--md-sys-color-on-surface-variant)] max-w-[240px] truncate"
                    :title="prob.accountEmail"
                  >
                    {{ prob.accountEmail }}
                  </span>
                </div>
                <span class="m3-body-medium shrink-0 whitespace-nowrap">
                  {{ prob.timestamp ? new Date(prob.timestamp).toLocaleTimeString() : '' }}
                </span>
              </div>

              <p class="m3-body-medium text-[var(--md-sys-color-on-surface)] leading-relaxed break-words">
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
                <div class="leading-relaxed min-w-0 break-words">
                  <strong class="text-[var(--md-sys-color-on-surface)]">{{ t('activity.howToFix') }} </strong>
                  {{ formatProblemAction(prob) }}
                </div>
              </div>

              <div
                v-if="prob.filePath"
                class="flex flex-wrap items-center justify-end gap-2 pt-0.5"
              >
                <M3ButtonGroup class="flex-wrap">
                  <M3Button
                    variant="text"
                    size="xs"
                    icon="folder_open"
                    :aria-label="t('activity.revealInFolderAria', { name: prob.fileName || basenameFromPath(prob.filePath) })"
                    :title="t('activity.revealInFolder')"
                    @click="handleRevealInFolder(prob.filePath)"
                  >
                    <span>{{ t('activity.revealInFolder') }}</span>
                  </M3Button>
                  <M3Button
                    variant="tonal"
                    size="xs"
                    icon="refresh"
                    :loading="retryingPath === prob.filePath"
                    :aria-label="t('activity.retryItemAria', { name: prob.fileName || basenameFromPath(prob.filePath) })"
                    @click="handleRetryProblem(prob)"
                  >
                    <span>{{ t('activity.retryItem') }}</span>
                  </M3Button>
                </M3ButtonGroup>
              </div>
            </div>

            <div
              v-if="problems.length === 0"
              class="flex flex-col items-center justify-center gap-2.5 p-6 text-center m3-body-medium"
            >
              <M3Shape
                name="4-leaf-clover"
                :size="56"
                tone="success"
              >
                <M3Icon
                  name="check_circle"
                  :filled="true"
                  :size="24"
                />
              </M3Shape>
              <span>{{ t('activity.noProblems') }}</span>
            </div>
          </div>
        </div>
      </div>

      <!-- Column 2: Searchable Persistent Backup History -->
      <div class="flex flex-col gap-6 min-w-0">
        <div class="flex flex-col gap-4 rounded-[var(--md-sys-shape-corner-extra-large-increased)] bg-[var(--md-sys-color-surface-container)] p-5">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div class="flex items-center gap-2 text-[var(--md-sys-color-primary)] min-w-0">
              <M3Icon
                name="cloud_done"
                :size="20"
                class="shrink-0"
              />
              <h2 class="m3-headline-small-emphasized text-[var(--md-sys-color-on-surface)]">
                {{ t('activity.backupHistory') }}
              </h2>
            </div>
            <div class="flex items-center gap-2 shrink-0">
              <span class="m3-body-medium whitespace-nowrap">
                {{ t('activity.recentBatches') }}
              </span>
              <M3Button
                v-if="runs.length > 0 || totalRuns > 0"
                variant="text"
                size="xs"
                @click="clearBackupHistory"
              >
                <span>{{ t('activity.clear') }}</span>
              </M3Button>
            </div>
          </div>

          <!-- Search & Status Filter Toolbar -->
          <div class="flex flex-col gap-3">
            <M3SearchBar
              id="activity-history-search"
              v-model="searchQuery"
              :placeholder="t('activity.searchPlaceholder')"
              :aria-label="t('activity.searchPlaceholder')"
              :clear-label="t('activity.clearSearchAria')"
              @clear="clearSearch"
            />

            <div
              role="group"
              :aria-label="t('activity.filterAria')"
              class="flex flex-wrap items-center gap-2 max-w-full"
            >
              <M3Chip
                v-for="opt in statusFilterOptions"
                :key="opt.id"
                variant="filter"
                :selected="statusFilter === opt.id"
                :label="opt.label"
                :icon="opt.icon"
                @click="setStatusFilter(opt.id)"
              />
            </div>
          </div>

          <!-- Initial Loading State -->
          <div
            v-if="isLoadingRuns && runs.length === 0"
            class="flex items-center justify-center py-10"
          >
            <M3LoadingIndicator size="md" />
          </div>

          <!-- Runs List -->
          <div
            v-else-if="runs.length > 0"
            class="flex flex-col gap-1"
          >
            <div
              v-for="run in runs"
              :key="run.id"
              data-history-run
              class="m3-surface-transition rounded-[var(--md-sys-shape-corner-extra-small)] first:rounded-t-[var(--md-sys-shape-corner-medium)] last:rounded-b-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container-low)] overflow-hidden"
            >
              <!-- Batch Header + Sibling Actions (no nested buttons) -->
              <div class="flex flex-col gap-2 p-3 sm:p-4">
                <button
                  type="button"
                  data-run-toggle
                  class="m3-surface-transition flex w-full min-h-12 items-center justify-between gap-3 rounded-[var(--md-sys-shape-corner-small)] px-1.5 py-1 text-left cursor-pointer hover:bg-[var(--md-sys-color-surface-container-high)]"
                  :aria-expanded="selectedRunId === run.id"
                  :aria-label="t('activity.toggleRunAria', { name: formatRunTitle(run) })"
                  @click="toggleRunExpand(run.id)"
                >
                  <div class="flex items-center gap-3 min-w-0 flex-1">
                    <div
                      class="flex size-10 shrink-0 items-center justify-center rounded-[var(--md-sys-shape-corner-small)]"
                      :class="run.source === 'watched'
                        ? 'bg-[var(--md-sys-color-tertiary-container)] text-[var(--md-sys-color-on-tertiary-container)]'
                        : 'bg-[var(--md-sys-color-primary-container)] text-[var(--md-sys-color-on-primary-container)]'"
                    >
                      <M3Icon
                        :name="run.source === 'watched' ? 'folder_special' : 'backup'"
                        :size="20"
                      />
                    </div>
                    <div class="flex flex-col min-w-0 flex-1 gap-0.5">
                      <div class="flex flex-wrap items-center gap-x-2 gap-y-0.5 min-w-0">
                        <span class="m3-title-medium text-[var(--md-sys-color-on-surface)] truncate">
                          {{ formatRunTitle(run) }}
                        </span>
                        <span class="m3-body-small text-[var(--md-sys-color-on-surface-variant)] shrink-0 whitespace-nowrap">
                          {{ formatRunTimestamp(run) }}
                        </span>
                      </div>
                      <span class="m3-body-medium">
                        {{ t('activity.batchSummary', { count: run.totalCount, duration: formatDuration(run.durationMs), size: formatBytes(run.totalBytes) }) }}
                      </span>
                    </div>
                  </div>

                  <div class="flex items-center gap-2 shrink-0">
                    <span
                      class="rounded-full px-3 py-1 m3-label-large shrink-0 whitespace-nowrap"
                      :class="runStatusPillClass(run)"
                    >
                      {{ formatRunStatusLabel(run) }}
                    </span>
                    <M3Icon
                      name="expand_more"
                      :size="20"
                      class="m3-expand-chevron shrink-0 text-[var(--md-sys-color-on-surface-variant)]"
                      :class="selectedRunId === run.id ? 'rotate-180' : ''"
                    />
                  </div>
                </button>

                <!-- Sibling Meta & Action Bar -->
                <div class="flex flex-wrap items-center justify-between gap-2 px-1.5">
                  <div class="flex flex-wrap items-center gap-1.5 min-w-0">
                    <span
                      v-if="run.source === 'watched'"
                      class="inline-flex items-center rounded-full bg-[var(--md-sys-color-tertiary-container)] px-2.5 py-0.5 m3-label-small text-[var(--md-sys-color-on-tertiary-container)] shrink-0"
                    >
                      {{ formatSourceLabel(run.source) }}
                    </span>
                    <span
                      v-if="run.accountEmail"
                      class="inline-flex items-center rounded-full bg-[var(--md-sys-color-surface-container-high)] px-2.5 py-0.5 m3-label-small text-[var(--md-sys-color-on-surface-variant)] max-w-[240px] truncate"
                      :title="run.accountEmail"
                    >
                      {{ run.accountEmail }}
                    </span>
                  </div>

                  <div class="flex flex-wrap items-center gap-1.5 shrink-0">
                    <M3Button
                      v-if="run.failedCount > 0"
                      variant="tonal"
                      size="s"
                      icon="refresh"
                      :loading="retryingRunId === run.id"
                      @click="handleRetryRun(run.id)"
                    >
                      <span>{{ t('activity.retryFailed') }}</span>
                    </M3Button>

                    <M3IconButton
                      icon="delete_outline"
                      variant="standard"
                      size="s"
                      destructive
                      :disabled="deletingRunId === run.id"
                      :aria-label="t('activity.deleteRunAria')"
                      :title="t('activity.deleteRunAria')"
                      @click="handleDeleteRun(run.id)"
                    />
                  </div>
                </div>
              </div>

              <!-- Expandable Files in Run -->
              <div
                class="m3-expand-collapse grid"
                :class="selectedRunId === run.id ? 'grid-rows-[1fr] opacity-100' : 'grid-rows-[0fr] opacity-0 pointer-events-none'"
              >
                <div class="overflow-hidden">
                  <div class="flex flex-col bg-[var(--md-sys-color-surface-container-high)] p-3.5 sm:p-4 gap-2.5">
                    <div class="flex flex-wrap items-center justify-between gap-2 px-1 m3-label-small text-[var(--md-sys-color-on-surface-variant)]">
                      <span>{{ t('activity.filesInRun', { count: runItemsTotal || runItems.length }) }}</span>
                      <span v-if="run.uploadedCount > 0">{{ t('activity.uploadedCount', { count: run.uploadedCount }) }}</span>
                    </div>

                    <div
                      v-if="isLoadingItems && runItems.length === 0"
                      class="flex items-center justify-center py-6"
                    >
                      <M3LoadingIndicator size="sm" />
                    </div>

                    <div
                      v-else-if="runItems.length === 0"
                      class="py-4 text-center m3-body-medium"
                    >
                      {{ hasActiveFilters ? t('activity.noMatchingItems') : t('activity.noFileLogs') }}
                    </div>

                    <div
                      v-else
                      class="flex flex-col gap-1 max-h-72 overflow-y-auto pr-1"
                    >
                      <div
                        v-for="item in runItems"
                        :key="item.id"
                        data-history-item
                        class="flex flex-col gap-1.5 rounded-[var(--md-sys-shape-corner-extra-small)] first:rounded-t-[var(--md-sys-shape-corner-medium)] last:rounded-b-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container-lowest)] px-3.5 py-2.5"
                      >
                        <div class="flex items-center justify-between gap-2.5 min-w-0">
                          <div class="flex items-center gap-2 min-w-0 flex-1">
                            <M3Icon
                              :name="item.status === 'FAILED' ? 'error' : item.status === 'SKIPPED' ? 'skip_next' : 'check_circle'"
                              :size="18"
                              class="shrink-0"
                              :class="item.status === 'FAILED' ? 'text-[var(--md-sys-color-error)]' : item.status === 'SKIPPED' ? 'text-[var(--md-sys-color-on-surface-variant)]' : 'text-[var(--md-sys-color-primary)]'"
                            />
                            <span
                              class="truncate m3-mono m3-body-medium text-[var(--md-sys-color-on-surface)]"
                              :title="item.filePath || item.fileName"
                            >
                              {{ item.fileName || basenameFromPath(item.filePath) }}
                            </span>
                          </div>

                          <div class="flex items-center gap-2 shrink-0">
                            <span
                              v-if="item.sizeBytes"
                              class="m3-body-small text-[var(--md-sys-color-on-surface-variant)] whitespace-nowrap"
                            >
                              {{ formatBytes(item.sizeBytes) }}
                            </span>
                            <span
                              class="rounded-full px-2 py-0.5 m3-label-small whitespace-nowrap"
                              :class="item.status === 'FAILED'
                                ? 'bg-[var(--md-sys-color-error-container)] text-[var(--md-sys-color-on-error-container)]'
                                : item.status === 'SKIPPED'
                                  ? 'bg-[var(--md-sys-color-surface-container-highest)] text-[var(--md-sys-color-on-surface-variant)]'
                                  : 'bg-[var(--md-sys-color-primary-container)] text-[var(--md-sys-color-on-primary-container)]'"
                            >
                              {{ item.status === 'UPLOADED' ? t('upload.completed') : item.status === 'SKIPPED' ? t('thread.skipped') : t('upload.failed') }}
                            </span>
                          </div>
                        </div>

                        <div
                          v-if="item.errorMessage || item.skipReason || item.filePath"
                          class="flex flex-wrap items-center justify-between gap-2 pl-6"
                        >
                          <span
                            v-if="item.errorMessage || item.skipReason"
                            class="min-w-[160px] flex-1 m3-body-small text-[var(--md-sys-color-on-surface-variant)] break-words"
                          >
                            {{ item.errorMessage || item.skipReason }}
                          </span>
                          <span v-else />

                          <div
                            v-if="item.filePath"
                            class="flex items-center gap-1.5 shrink-0 ml-auto"
                          >
                            <M3Button
                              v-if="item.status === 'FAILED'"
                              variant="tonal"
                              size="xs"
                              icon="refresh"
                              :loading="retryingPath === item.filePath"
                              :aria-label="t('activity.retryItemAria', { name: item.fileName || basenameFromPath(item.filePath) })"
                              @click="handleRetryItem(item.filePath, item.fileName, item.accountEmail)"
                            >
                              <span>{{ t('activity.retryItem') }}</span>
                            </M3Button>

                            <M3Button
                              variant="text"
                              size="xs"
                              icon="folder_open"
                              :aria-label="t('activity.revealInFolderAria', { name: item.fileName || basenameFromPath(item.filePath) })"
                              :title="t('activity.revealInFolder')"
                              @click="handleRevealInFolder(item.filePath)"
                            />
                          </div>
                        </div>
                      </div>
                    </div>

                    <div
                      v-if="runItems.length < runItemsTotal"
                      class="flex justify-center pt-1"
                    >
                      <M3Button
                        variant="tonal"
                        size="xs"
                        :loading="isLoadingMoreItems"
                        @click="loadMoreItems"
                      >
                        <span>{{ t('activity.loadMoreItems') }}</span>
                      </M3Button>
                    </div>
                  </div>
                </div>
              </div>
            </div>

            <!-- Load More Runs -->
            <div
              v-if="runs.length < totalRuns"
              class="flex justify-center pt-2"
            >
              <M3Button
                variant="tonal"
                size="s"
                :loading="isLoadingMoreRuns"
                @click="loadMoreRuns"
              >
                <span>{{ t('activity.loadMoreRuns') }}</span>
              </M3Button>
            </div>
          </div>

          <!-- Empty State -->
          <div
            v-else
            class="flex flex-col items-center justify-center gap-2.5 p-6 text-center m3-body-medium"
          >
            <M3Shape
              name="arch"
              :size="56"
              tone="surface-high"
            >
              <M3Icon
                :name="hasActiveFilters ? 'search_off' : 'cloud_done'"
                :size="22"
              />
            </M3Shape>
            <span>{{ hasActiveFilters ? t('activity.noMatchingRuns') : t('activity.noRecentBatches') }}</span>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.m3-activity-shell {
  container-type: inline-size;
  container-name: activity-shell;
}

.m3-activity-grid {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 1.5rem;
}

@container activity-shell (min-width: 820px) {
  .m3-activity-grid {
    grid-template-columns: repeat(2, minmax(0, 1fr));
  }
}

.m3-activity-col {
  container-type: inline-size;
  container-name: activity-col;
}

.m3-activity-kpis {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: 1rem;
}

@container activity-shell (min-width: 720px) {
  .m3-activity-kpis {
    grid-template-columns: repeat(3, minmax(0, 1fr));
  }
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

@media (prefers-reduced-motion: reduce) {
  .m3-expand-chevron,
  .m3-expand-collapse {
    transition:
      opacity var(--md-sys-motion-effects-fast),
      background-color var(--md-sys-motion-effects-fast),
      color var(--md-sys-motion-effects-fast) !important;
    transform: none !important;
  }
}
</style>
