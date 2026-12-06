<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  clearMockCircuitBreaker,
  detectDebugBuild,
  initMockMode,
  isDevMode,
  mockLogEntries,
  mockState,
  setMockView,
  toggleMockMode,
  triggerMockCircuitBreaker,
} from './utils/mockMode'

const { t } = useI18n()
import { replayLaunch } from './utils/launchState'
import {
  FLICKER_FLAGS,
  isFlickerFlagActive,
  setFlickerFlag,
  type FlickerFlag,
} from './utils/flickerDebug'
import { ConfigManager } from '../bindings/app/core'
import type { LogEntry } from '../bindings/app/core/models'
import { Clipboard, Events } from '@wailsio/runtime'
import { toast } from 'vue-sonner'
import { preferencesState, refreshPreferences, setNotifyOnComplete } from './utils/configStore'
import M3Button from './components/ui/M3Button.vue'
import M3ButtonGroup from './components/ui/M3ButtonGroup.vue'
import M3Chip from './components/ui/M3Chip.vue'
import M3Icon from './components/ui/M3Icon.vue'
import M3SearchBar from './components/ui/M3SearchBar.vue'
import M3Shape from './components/ui/M3Shape.vue'
import M3Switch from './components/ui/M3Switch.vue'
import DiagnosticsModal from './components/DiagnosticsModal.vue'

async function handleNotifyToggle(enabled: boolean) {
  try {
    await setNotifyOnComplete(enabled)
  } catch {
    toast.error(t('settings.saveFailed'))
  }
}

interface Props {
  liveLogs?: LogEntry[]
}

const props = withDefaults(defineProps<Props>(), {
  liveLogs: () => [],
})

const emit = defineEmits<{
  (e: 'clear-logs'): void
  (e: 'preview-onboarding'): void
}>()

const showDiagnosticsModal = ref(false)
const activeSection = ref<'previews' | 'circuit' | 'logs' | 'flicker'>(isDevMode() ? 'previews' : 'logs')

watch(() => isDevMode(), (dev) => {
  if (!dev) {
    activeSection.value = 'logs'
  }
})

const flagsState = ref<Record<FlickerFlag, boolean>>({
  noanim: isFlickerFlagActive('noanim'),
  nobackdrop: isFlickerFlagActive('nobackdrop'),
  nostate: isFlickerFlagActive('nostate'),
  nolaunch: isFlickerFlagActive('nolaunch'),
  nowave: isFlickerFlagActive('nowave'),
})

function toggleFlag(flag: FlickerFlag) {
  const next = !flagsState.value[flag]
  flagsState.value[flag] = next
  setFlickerFlag(flag, next)
}

async function openDevTools() {
  try {
    await ConfigManager.ToggleDevTools()
  } catch (err) {
    console.error('Failed to toggle devtools:', err)
  }
}

// Logs section state
const logLevel = ref<'ALL' | 'INFO' | 'WARN' | 'ERROR'>('ALL')
const logLevelOptions = computed(() => [
  { id: 'ALL' as const, label: t('activity.filterAll'), icon: 'filter_list' },
  { id: 'INFO' as const, label: 'Info', icon: 'info' },
  { id: 'WARN' as const, label: 'Warn', icon: 'warning' },
  { id: 'ERROR' as const, label: 'Error', icon: 'error' },
])

function formatLogLevel(level?: string): string {
  if (!level) return ''
  const normalized = level.trim().toLowerCase()
  if (!normalized) return ''
  return normalized.charAt(0).toUpperCase() + normalized.slice(1)
}
const searchQuery = ref('')
const fetchedLogs = ref<LogEntry[]>([])
const isFetchingLogs = ref(false)
const copied = ref(false)
const maskFilenames = ref(false)
const mockLogsCleared = ref(false)
let copyResetTimer: ReturnType<typeof setTimeout> | null = null
let testNotificationTimer: ReturnType<typeof setTimeout> | null = null

watch(() => mockState.enabled, () => {
  mockLogsCleared.value = false
})

function anonymizeIdentifier(prefix: string, raw?: string, preserveExt = false): string {
  if (!raw) return ''
  let ext = ''
  if (preserveExt) {
    const dotIndex = raw.lastIndexOf('.')
    ext = dotIndex !== -1 ? raw.substring(dotIndex) : ''
  }
  let hash = 0
  for (let i = 0; i < raw.length; i++) {
    hash = (hash * 31 + raw.charCodeAt(i)) >>> 0
  }
  const hex = hash.toString(16).padStart(4, '0').slice(-4)
  return `${prefix}_${hex}${ext}`
}

function anonymizeFileName(fileName?: string): string {
  return anonymizeIdentifier('media', fileName, true)
}

function sanitizeUserMessage(msg?: string, fileName?: string): string {
  if (!msg) return ''
  let sanitized = msg
  // Redact Bearer tokens and credential query/cookie parameters first
  sanitized = sanitized.replace(/Bearer\s+[A-Za-z0-9._~+/=-]+/g, 'Bearer [redacted]')
  sanitized = sanitized.replace(/\b(oauth_token|Token|MasterToken|auth|androidId)=[^\s&;,"']+/g, '$1=[redacted]')
  // Replace full filesystem paths first (including paths with spaces and single-slash Unix root files)
  sanitized = sanitized.replace(
    /(?:[a-zA-Z]:[/\\]|\/)(?:[^\r\n/\\:"*?<>|]+[/\\])*([^\r\n/:\\"*?<>|\s]+(?:\.[^\r\n/:\\"*?<>|\s]+)?)/g,
    (match, base) => {
      if (match.startsWith('//')) return match
      return anonymizeFileName(base)
    },
  )
  // Mask standalone fileName occurrences if not already replaced inside a path
  if (fileName) {
    const masked = anonymizeFileName(fileName)
    if (!sanitized.includes(masked)) {
      sanitized = sanitized.replaceAll(fileName, masked)
    }
  }
  // Redact account email addresses in diagnostic/auth error messages
  sanitized = sanitized.replace(/\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b/g, (email) =>
    anonymizeIdentifier('account', email.toLowerCase(), false),
  )
  return sanitized
}

async function loadBackendLogs() {
  isFetchingLogs.value = true
  try {
    const res = await ConfigManager.GetLogEntries(1000, 'ALL')
    if (Array.isArray(res)) {
      fetchedLogs.value = res
    }
  } catch {
    // Non-wails / fallback
  } finally {
    isFetchingLogs.value = false
  }
}

const allLogs = computed(() => {
  if (props.liveLogs.length === 0 && fetchedLogs.value.length === 0) {
    if (mockState.enabled && !mockLogsCleared.value) {
      return mockLogEntries
    }
    return []
  }
  if (props.liveLogs.length === 0) return fetchedLogs.value
  if (fetchedLogs.value.length === 0) return props.liveLogs

  const seen = new Set<string>()
  const merged: LogEntry[] = []
  for (const entry of props.liveLogs) {
    if (!seen.has(entry.id)) {
      seen.add(entry.id)
      merged.push(entry)
    }
  }
  for (const entry of fetchedLogs.value) {
    if (!seen.has(entry.id)) {
      seen.add(entry.id)
      merged.push(entry)
    }
  }
  return merged
})

const filteredLogs = computed(() => {
  return allLogs.value.filter((entry) => {
    if (logLevel.value !== 'ALL' && entry.level !== logLevel.value) {
      return false
    }
    if (!searchQuery.value) return true
    const q = searchQuery.value.toLowerCase()
    return (
      (entry.userMessage || '').toLowerCase().includes(q) ||
      (entry.rawError || '').toLowerCase().includes(q) ||
      (entry.fileName || '').toLowerCase().includes(q) ||
      (entry.category || '').toLowerCase().includes(q)
    )
  })
})

async function copyLogs() {
  try {
    const text = filteredLogs.value
      .map((e) => {
        const fileName = maskFilenames.value && e.fileName ? anonymizeFileName(e.fileName) : e.fileName
        const rawMsg = e.userMessage || e.rawError || ''
        const msg = maskFilenames.value ? sanitizeUserMessage(rawMsg, e.fileName) : rawMsg
        const parsed = new Date(e.timestamp)
        const tsLabel = !Number.isNaN(parsed.getTime()) ? parsed.toISOString() : String(e.timestamp || '')
        return `[${tsLabel}] [${e.level}] [${e.category}] ${fileName ? fileName + ': ' : ''}${msg}`
      })
      .join('\n')
    await Clipboard.SetText(text)
    copied.value = true
    if (copyResetTimer) {
      clearTimeout(copyResetTimer)
    }
    copyResetTimer = setTimeout(() => {
      copyResetTimer = null
      copied.value = false
    }, 1500)
  } catch {
    toast.error(t('developer.toastFailed'))
  }
}

function clearLogsView() {
  fetchedLogs.value = []
  mockLogsCleared.value = true
  emit('clear-logs')
}

const isTestingNotification = ref(false)

async function testNotification() {
  isTestingNotification.value = true
  try {
    await Events.Emit('dev:test-notification', {
      title: 'Lumen',
      body: t('notification.testNotificationBody'),
    })
    toast.info(t('developer.toastSent'))
  } catch {
    toast.error(t('developer.toastFailed'))
  } finally {
    if (testNotificationTimer) {
      clearTimeout(testNotificationTimer)
    }
    testNotificationTimer = setTimeout(() => {
      testNotificationTimer = null
      isTestingNotification.value = false
    }, 500)
  }
}

onMounted(async () => {
  await detectDebugBuild()
  if (!isDevMode()) {
    activeSection.value = 'logs'
  } else {
    initMockMode()
  }
  loadBackendLogs()
  refreshPreferences()
})

onUnmounted(() => {
  if (copyResetTimer) {
    clearTimeout(copyResetTimer)
    copyResetTimer = null
  }
  if (testNotificationTimer) {
    clearTimeout(testNotificationTimer)
    testNotificationTimer = null
  }
})
</script>

<template>
  <div class="m3-dev-shell flex h-full w-full flex-1 flex-col select-none p-2 pb-12 mx-auto max-w-[1500px] gap-6">
    <!-- Header -->
    <div class="m3-dev-header flex flex-wrap items-start justify-between gap-4">
      <div class="flex items-center gap-4 min-w-[260px] flex-1">
        <M3Shape
          name="pixel-circle"
          :size="48"
          tone="tertiary"
        >
          <M3Icon
            name="terminal"
            :size="24"
          />
        </M3Shape>
        <div class="flex flex-col gap-0.5 min-w-[220px] flex-1">
          <div class="flex flex-wrap items-center gap-2 min-w-0">
            <h1 class="m3-headline-large-emphasized text-[var(--md-sys-color-on-surface)]">
              {{ t('developer.title') }}
            </h1>
            <span
              v-if="isDevMode()"
              class="rounded-full bg-[var(--md-sys-color-tertiary-container)] text-[var(--md-sys-color-on-tertiary-container)] px-2.5 py-0.5 m3-label-small shrink-0"
            >
              Debug
            </span>
          </div>
          <p class="m3-body-medium leading-relaxed">
            {{ isDevMode() ? t('developer.subtitleDev') : t('developer.subtitleProd') }}
          </p>
        </div>
      </div>

      <!-- Header Action Button Group -->
      <M3ButtonGroup class="flex-wrap max-w-full">
        <M3Button
          v-if="isDevMode()"
          variant="tonal"
          size="s"
          icon="terminal"
          :title="t('developer.toggleDevToolsTitle')"
          @click="openDevTools"
        >
          {{ t('developer.devTools') }}
        </M3Button>
        <M3Button
          v-if="isDevMode()"
          :variant="mockState.enabled ? 'filled' : 'outlined'"
          size="s"
          icon="science"
          @click="toggleMockMode"
        >
          {{ mockState.enabled ? t('developer.mockModeActive') : t('developer.enableMockMode') }}
        </M3Button>
        <M3Button
          variant="tonal"
          size="s"
          icon="monitor_heart"
          data-testid="developer-diagnostics-btn"
          @click="showDiagnosticsModal = true"
        >
          {{ t('developer.selfDiagnostics') }}
        </M3Button>
        <M3Button
          variant="tonal"
          size="s"
          icon="replay"
          :title="t('developer.replaySplashTitle')"
          @click="replayLaunch"
        >
          {{ t('developer.replayLaunch') }}
        </M3Button>
      </M3ButtonGroup>
    </div>

    <!-- Section Navigation Tabs (M3 Expressive connected button group - debug builds only) -->
    <M3ButtonGroup
      v-if="isDevMode()"
      :connected="true"
      class="flex-wrap w-fit max-w-full"
    >
      <M3Button
        size="s"
        :toggle="true"
        :selected="activeSection === 'previews'"
        :variant="activeSection === 'previews' ? 'tonal' : 'text'"
        icon="visibility"
        @click="activeSection = 'previews'"
      >
        {{ t('developer.previews') }}
      </M3Button>

      <M3Button
        size="s"
        :toggle="true"
        :selected="activeSection === 'circuit'"
        :variant="activeSection === 'circuit' ? 'tonal' : 'text'"
        icon="gpp_maybe"
        @click="activeSection = 'circuit'"
      >
        {{ t('developer.circuit') }}
      </M3Button>

      <M3Button
        size="s"
        :toggle="true"
        :selected="activeSection === 'logs'"
        :variant="activeSection === 'logs' ? 'tonal' : 'text'"
        icon="list_alt"
        @click="activeSection = 'logs'"
      >
        {{ t('developer.logs') }}
      </M3Button>

      <M3Button
        size="s"
        :toggle="true"
        :selected="activeSection === 'flicker'"
        :variant="activeSection === 'flicker' ? 'tonal' : 'text'"
        icon="tune"
        @click="activeSection = 'flicker'"
      >
        {{ t('developer.flicker') }}
      </M3Button>
    </M3ButtonGroup>

    <!-- SECTION 1: Mock Previews -->
    <div
      v-if="activeSection === 'previews'"
      class="flex flex-col gap-6"
    >
      <div class="rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container)] p-6 flex flex-col gap-4">
        <div class="flex flex-col gap-1">
          <h2 class="m3-headline-small-emphasized text-[var(--md-sys-color-on-surface)] flex items-center gap-2">
            <M3Icon
              name="preview"
              :size="20"
              class="text-[var(--md-sys-color-primary)]"
            />
            {{ t('developer.previewsTitle') }}
          </h2>
          <p class="m3-body-medium">
            {{ t('developer.previewsSubtitle') }}
          </p>
        </div>

        <M3ButtonGroup class="flex-wrap pt-2 max-w-full">
          <M3Button
            size="s"
            :toggle="true"
            :selected="mockState.enabled && mockState.currentView === 'empty'"
            :variant="mockState.enabled && mockState.currentView === 'empty' ? 'filled' : 'tonal'"
            icon="crop_square"
            @click="setMockView('empty')"
          >
            {{ t('developer.previewEmpty') }}
          </M3Button>

          <M3Button
            size="s"
            :toggle="true"
            :selected="mockState.enabled && mockState.currentView === 'drop'"
            :variant="mockState.enabled && mockState.currentView === 'drop' ? 'filled' : 'tonal'"
            icon="cloud_upload"
            @click="setMockView('drop')"
          >
            {{ t('developer.previewDrop') }}
          </M3Button>

          <M3Button
            size="s"
            :toggle="true"
            :selected="mockState.enabled && mockState.currentView === 'indexing'"
            :variant="mockState.enabled && mockState.currentView === 'indexing' ? 'filled' : 'tonal'"
            icon="manage_search"
            @click="setMockView('indexing')"
          >
            {{ t('developer.previewIndexing') }}
          </M3Button>

          <M3Button
            size="s"
            :toggle="true"
            :selected="mockState.enabled && mockState.currentView === 'album'"
            :variant="mockState.enabled && mockState.currentView === 'album' ? 'filled' : 'tonal'"
            icon="folder_special"
            @click="setMockView('album')"
          >
            {{ t('developer.previewAlbum') }}
          </M3Button>

          <M3Button
            size="s"
            :toggle="true"
            :selected="mockState.enabled && mockState.currentView === 'uploading'"
            :variant="mockState.enabled && mockState.currentView === 'uploading' ? 'filled' : 'tonal'"
            icon="sync"
            @click="setMockView('uploading')"
          >
            {{ t('developer.previewUploading') }}
          </M3Button>

          <M3Button
            size="s"
            :toggle="true"
            :selected="mockState.enabled && mockState.currentView === 'results'"
            :variant="mockState.enabled && mockState.currentView === 'results' ? 'filled' : 'tonal'"
            icon="check_circle"
            @click="setMockView('results')"
          >
            {{ t('developer.previewResults') }}
          </M3Button>

          <M3Button
            size="s"
            variant="tonal"
            icon="auto_fix_high"
            data-testid="developer-preview-onboarding-btn"
            @click="emit('preview-onboarding')"
          >
            {{ t('developer.previewOnboarding') }}
          </M3Button>
        </M3ButtonGroup>
      </div>

      <!-- Desktop Notifications Test Card -->
      <div class="rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container)] p-6 flex flex-col gap-4">
        <div class="m3-dev-notify-row flex flex-col justify-between gap-4">
          <div class="flex flex-col gap-1 min-w-0">
            <h2 class="m3-headline-small-emphasized text-[var(--md-sys-color-on-surface)] flex items-center gap-2">
              <M3Icon
                name="notifications"
                :size="20"
                class="text-[var(--md-sys-color-primary)] shrink-0"
              />
              {{ t('developer.notificationsTitle') }}
            </h2>
            <p class="m3-body-medium">
              {{ t('developer.notificationsSubtitle') }}
            </p>
          </div>

          <div class="flex flex-wrap items-center gap-3 shrink-0">
            <div class="flex items-center gap-3 bg-[var(--md-sys-color-surface-container-high)] px-3.5 py-1.5 rounded-[var(--md-sys-shape-corner-full)]">
              <span class="m3-label-large text-[var(--md-sys-color-on-surface)]">
                {{ t('developer.notifyOnComplete') }}
              </span>
              <M3Switch
                id="dev-notifications-switch"
                :model-value="preferencesState.notifyOnComplete"
                :aria-label="t('developer.notificationsToggleAria')"
                @update:model-value="handleNotifyToggle"
              />
            </div>

            <M3Button
              variant="filled"
              size="s"
              icon="notifications_active"
              :disabled="isTestingNotification"
              @click="testNotification"
            >
              {{ t('developer.testNotification') }}
            </M3Button>
          </div>
        </div>
      </div>
    </div>

    <!-- SECTION 2: Circuit Breaker Simulation -->
    <div
      v-if="activeSection === 'circuit'"
      class="flex flex-col gap-6"
    >
      <div class="rounded-[var(--md-sys-shape-corner-extra-large-increased)] bg-[var(--md-sys-color-surface-container)] p-5 flex flex-col gap-4">
        <div class="flex flex-col gap-1">
          <h2 class="m3-headline-small-emphasized text-[var(--md-sys-color-on-surface)] flex items-center gap-2">
            <M3Icon
              name="gpp_maybe"
              :size="20"
              class="text-[var(--md-sys-color-tertiary)]"
            />
            {{ t('developer.circuitsTitle') }}
          </h2>
          <p class="m3-body-medium">
            {{ t('developer.circuitsSubtitle') }}
          </p>
        </div>

        <div class="grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3 pt-2">
          <div class="rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container-low)] p-4 flex flex-col justify-between gap-3">
            <div>
              <span class="m3-title-medium text-[var(--md-sys-color-tertiary)]">{{ t('developer.c401Title') }}</span>
              <p class="m3-body-medium mt-1">
                {{ t('developer.c401Desc') }}
              </p>
            </div>
            <M3Button
              variant="tonal"
              size="s"
              icon="login"
              @click="triggerMockCircuitBreaker('SIGN_IN_REQUIRED')"
            >
              {{ t('developer.c401Trigger') }}
            </M3Button>
          </div>

          <div class="rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container-low)] p-4 flex flex-col justify-between gap-3">
            <div>
              <span class="m3-title-medium text-[var(--md-sys-color-error)]">{{ t('developer.c403Title') }}</span>
              <p class="m3-body-medium mt-1">
                {{ t('developer.c403Desc') }}
              </p>
            </div>
            <M3Button
              variant="tonal"
              destructive
              size="s"
              icon="block"
              @click="triggerMockCircuitBreaker('ACCOUNT_RESTRICTED')"
            >
              {{ t('developer.c403Trigger') }}
            </M3Button>
          </div>

          <div class="rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container-low)] p-4 flex flex-col justify-between gap-3">
            <div>
              <span class="m3-title-medium text-[var(--md-sys-color-primary)]">{{ t('developer.c429Title') }}</span>
              <p class="m3-body-medium mt-1">
                {{ t('developer.c429Desc') }}
              </p>
            </div>
            <M3Button
              variant="tonal"
              size="s"
              icon="speed"
              @click="triggerMockCircuitBreaker('RATE_LIMITED')"
            >
              {{ t('developer.c429Trigger') }}
            </M3Button>
          </div>

          <div class="rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container-low)] p-4 flex flex-col justify-between gap-3">
            <div>
              <span class="m3-title-medium text-[var(--md-sys-color-on-surface)]">{{ t('developer.resetStateTitle') }}</span>
              <p class="m3-body-medium mt-1">
                {{ t('developer.resetStateDesc') }}
              </p>
            </div>
            <M3Button
              variant="outlined"
              size="s"
              icon="check_circle"
              @click="clearMockCircuitBreaker"
            >
              {{ t('developer.clearState') }}
            </M3Button>
          </div>
        </div>
      </div>
    </div>

    <!-- SECTION 3: Live Logs -->
    <div
      v-if="activeSection === 'logs'"
      class="flex flex-col gap-4 flex-1 min-h-0"
    >
      <div class="rounded-[var(--md-sys-shape-corner-extra-large-increased)] bg-[var(--md-sys-color-surface-container)] p-5 flex flex-col gap-4 flex-1 min-h-0">
        <!-- Controls Bar -->
        <div class="m3-dev-logs-bar flex flex-col justify-between gap-3">
          <!-- Expressive Filter Chips -->
          <div
            role="group"
            :aria-label="t('developer.logs')"
            class="flex flex-wrap items-center gap-2 shrink-0"
          >
            <M3Chip
              v-for="opt in logLevelOptions"
              :key="opt.id"
              variant="filter"
              :selected="logLevel === opt.id"
              :label="opt.label"
              :icon="opt.icon"
              @click="logLevel = opt.id"
            />
          </div>

          <div class="flex flex-wrap items-center gap-2 min-w-0">
            <M3SearchBar
              id="dev-log-search"
              v-model="searchQuery"
              :placeholder="t('developer.searchPlaceholder')"
              :aria-label="t('developer.searchPlaceholder')"
              class="w-full sm:w-64 shrink-0"
            />

            <M3ButtonGroup class="flex-wrap shrink-0 max-w-full">
              <M3Button
                variant="tonal"
                size="s"
                icon="refresh"
                :disabled="isFetchingLogs"
                @click="loadBackendLogs"
              >
                {{ t('developer.refresh') }}
              </M3Button>

              <M3Button
                variant="tonal"
                size="s"
                icon="content_copy"
                @click="copyLogs"
              >
                {{ copied ? t('developer.copied') : t('developer.copy') }}
              </M3Button>

              <M3Button
                variant="tonal"
                size="s"
                :toggle="true"
                :selected="maskFilenames"
                :icon="maskFilenames ? 'visibility_off' : 'visibility'"
                @click="maskFilenames = !maskFilenames"
              >
                {{ maskFilenames ? t('developer.anonymized') : t('developer.anonymize') }}
              </M3Button>

              <M3Button
                variant="outlined"
                size="s"
                destructive
                icon="clear_all"
                @click="clearLogsView"
              >
                {{ t('developer.clearLogs') }}
              </M3Button>
            </M3ButtonGroup>
          </div>
        </div>

        <!-- Log Stream List -->
        <div class="flex flex-col gap-1 overflow-y-auto max-h-[550px] rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container-low)] p-2 m3-mono m3-body-medium flex-1 min-h-0">
          <div
            v-for="(entry, index) in filteredLogs"
            :key="`${entry.timestamp}-${index}`"
            class="flex items-start gap-2.5 px-3 py-2 rounded-[var(--md-sys-shape-corner-extra-small)] hover:bg-[var(--md-sys-color-surface-container-high)] transition-colors duration-[var(--md-sys-motion-duration-effects-fast)] ease-[var(--md-sys-motion-easing-fast-effects)]"
          >
            <span class="m3-label-small text-[var(--md-sys-color-on-surface-variant)] tabular-nums shrink-0 mt-0.5">
              {{ new Date(entry.timestamp).toLocaleTimeString() }}
            </span>

            <span
              class="rounded-full px-2 py-0.5 m3-badge-label shrink-0 mt-0.5"
              :class="{
                'bg-[var(--md-sys-color-primary-container)] text-[var(--md-sys-color-on-primary-container)]': entry.level === 'INFO',
                'bg-[var(--md-sys-color-tertiary-container)] text-[var(--md-sys-color-on-tertiary-container)]': entry.level === 'WARN',
                'bg-[var(--md-sys-color-error-container)] text-[var(--md-sys-color-on-error-container)]': entry.level === 'ERROR',
              }"
            >
              {{ formatLogLevel(entry.level) }}
            </span>

            <span class="rounded-full bg-[var(--md-sys-color-surface-container-high)] px-2 py-0.5 m3-badge-label text-[var(--md-sys-color-on-surface-variant)] shrink-0 mt-0.5">
              {{ entry.category || 'App' }}
            </span>

            <div class="flex flex-col min-w-0 flex-1">
              <span
                v-if="entry.fileName"
                class="m3-title-medium text-[var(--md-sys-color-on-surface)] truncate"
              >
                {{ maskFilenames ? anonymizeFileName(entry.fileName) : entry.fileName }}
              </span>
              <span class="m3-body-medium text-[var(--md-sys-color-on-surface)] break-all">
                {{ maskFilenames ? sanitizeUserMessage(entry.userMessage || entry.rawError, entry.fileName) : (entry.userMessage || entry.rawError || '') }}
              </span>
            </div>
          </div>

          <div
            v-if="filteredLogs.length === 0"
            class="p-8 text-center m3-body-medium"
          >
            {{ t('developer.noLogsMatch') }}
          </div>
        </div>
      </div>
    </div>

    <!-- SECTION 4: Graphics & Animation Toggles -->
    <div
      v-if="activeSection === 'flicker'"
      class="flex flex-col gap-3 max-w-[840px]"
    >
      <div class="flex flex-col gap-1 px-1">
        <h2 class="m3-headline-small-emphasized text-[var(--md-sys-color-on-surface)] flex items-center gap-2">
          <M3Icon
            name="tune"
            :size="20"
            class="text-[var(--md-sys-color-primary)]"
          />
          {{ t('developer.graphicsTitle') }}
        </h2>
        <p class="m3-body-medium">
          {{ t('developer.graphicsSubtitle') }}
        </p>
      </div>

      <div class="flex flex-col gap-1">
        <div
          v-for="flag in FLICKER_FLAGS"
          :key="flag"
          class="flex items-center justify-between gap-3 rounded-[var(--md-sys-shape-corner-extra-small)] first:rounded-t-[var(--md-sys-shape-corner-large-increased)] last:rounded-b-[var(--md-sys-shape-corner-large-increased)] bg-[var(--md-sys-color-surface-container)] p-4 transition-colors duration-[var(--md-sys-motion-duration-effects-fast)] ease-[var(--md-sys-motion-easing-fast-effects)] hover:bg-[var(--md-sys-color-surface-container-high)]"
        >
          <div class="flex flex-col min-w-0 pr-2">
            <span class="m3-mono m3-title-medium text-[var(--md-sys-color-on-surface)]">
              ?{{ flag }}=1
            </span>
            <span class="m3-body-medium mt-0.5">
              {{
                flag === 'noanim' ? t('developer.flagNoanim') :
                flag === 'nobackdrop' ? t('developer.flagNobackdrop') :
                flag === 'nostate' ? t('developer.flagNostate') :
                flag === 'nolaunch' ? t('developer.flagNolaunch') :
                t('developer.flagNowave')
              }}
            </span>
          </div>
          <M3Switch
            :id="`flag-${flag}`"
            :model-value="flagsState[flag]"
            :aria-label="t('developer.toggleFlagAria', { flag })"
            @update:model-value="toggleFlag(flag)"
          />
        </div>
      </div>
    </div>

    <DiagnosticsModal v-model="showDiagnosticsModal" />
  </div>
</template>

<style scoped>
.m3-dev-shell {
  container-type: inline-size;
  container-name: dev-shell;
}

@container dev-shell (min-width: 740px) {
  .m3-dev-notify-row {
    flex-direction: row;
    align-items: center;
  }
}

@container dev-shell (min-width: 880px) {
  .m3-dev-logs-bar {
    flex-direction: row;
    align-items: center;
  }
}
</style>
