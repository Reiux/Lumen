<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  clearMockCircuitBreaker,
  detectDebugBuild,
  initMockMode,
  isDevMode,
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
import M3Icon from './components/ui/M3Icon.vue'
import M3Switch from './components/ui/M3Switch.vue'
import M3TextField from './components/ui/M3TextField.vue'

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
}>()

const activeSection = ref<'previews' | 'circuit' | 'logs' | 'flicker'>(isDevMode() ? 'previews' : 'logs')

watch(() => isDevMode(), (dev) => {
  if (!dev) {
    activeSection.value = 'logs'
  }
})

const flagsState = ref<Record<FlickerFlag, boolean>>({
  noanim: isFlickerFlagActive('noanim'),
  nobackdrop: isFlickerFlagActive('nobackdrop'),
  noripple: isFlickerFlagActive('noripple'),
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
const searchQuery = ref('')
const fetchedLogs = ref<LogEntry[]>([])
const isFetchingLogs = ref(false)
const copied = ref(false)
const maskFilenames = ref(false)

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
    setTimeout(() => {
      copied.value = false
    }, 1500)
  } catch {
    toast.error(t('developer.toastFailed'))
  }
}

function clearLogsView() {
  fetchedLogs.value = []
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
    setTimeout(() => {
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
</script>

<template>
  <div class="flex h-full w-full flex-1 flex-col select-none p-2 mx-auto max-w-[1500px] gap-6">
    <!-- Header -->
    <div class="flex flex-col sm:flex-row sm:items-center justify-between gap-4">
      <div class="flex flex-col gap-1">
        <div class="flex items-center gap-2">
          <M3Icon
            name="terminal"
            :size="26"
            class="text-[var(--md-sys-color-primary)]"
          />
          <h1 class="m3-headline-large text-[var(--md-sys-color-on-surface)]">
            {{ t('developer.title') }}
          </h1>
          <span
            v-if="isDevMode()"
            class="rounded-full bg-[var(--md-sys-color-tertiary-container)] text-[var(--md-sys-color-on-tertiary-container)] px-2.5 py-0.5 m3-label-small"
          >
            Debug
          </span>
        </div>
        <p class="m3-body-medium leading-relaxed">
          {{ isDevMode() ? t('developer.subtitleDev') : t('developer.subtitleProd') }}
        </p>
      </div>

      <!-- Header Action Buttons -->
      <div class="flex items-center gap-3">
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
          icon="replay"
          :title="t('developer.replaySplashTitle')"
          @click="replayLaunch"
        >
          {{ t('developer.replayLaunch') }}
        </M3Button>
      </div>
    </div>

    <!-- Section Navigation Tabs (M3 Expressive segmented group - debug builds only) -->
    <div
      v-if="isDevMode()"
      class="flex flex-wrap items-center gap-2 p-1 rounded-[var(--md-sys-shape-corner-full)] bg-[var(--md-sys-color-surface-container)] w-fit"
    >
      <M3Button
        size="s"
        :toggle="true"
        :selected="activeSection === 'previews'"
        :variant="activeSection === 'previews' ? 'filled' : 'text'"
        icon="visibility"
        @click="activeSection = 'previews'"
      >
        {{ t('developer.previews') }}
      </M3Button>

      <M3Button
        size="s"
        :toggle="true"
        :selected="activeSection === 'circuit'"
        :variant="activeSection === 'circuit' ? 'filled' : 'text'"
        icon="gpp_maybe"
        @click="activeSection = 'circuit'"
      >
        {{ t('developer.circuit') }}
      </M3Button>

      <M3Button
        size="s"
        :toggle="true"
        :selected="activeSection === 'logs'"
        :variant="activeSection === 'logs' ? 'filled' : 'text'"
        icon="list_alt"
        @click="activeSection = 'logs'"
      >
        {{ t('developer.logs') }}
      </M3Button>

      <M3Button
        size="s"
        :toggle="true"
        :selected="activeSection === 'flicker'"
        :variant="activeSection === 'flicker' ? 'filled' : 'text'"
        icon="tune"
        @click="activeSection = 'flicker'"
      >
        {{ t('developer.flicker') }}
      </M3Button>
    </div>

    <!-- SECTION 1: Mock Previews -->
    <div
      v-if="activeSection === 'previews'"
      class="flex flex-col gap-6"
    >
      <div class="rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container)] p-6 flex flex-col gap-4">
        <div class="flex flex-col gap-1">
          <h2 class="m3-headline-small text-[var(--md-sys-color-on-surface)] flex items-center gap-2">
            <M3Icon name="preview" :size="20" class="text-[var(--md-sys-color-primary)]" />
            {{ t('developer.previewsTitle') }}
          </h2>
          <p class="m3-body-medium">
            {{ t('developer.previewsSubtitle') }}
          </p>
        </div>

        <div class="flex flex-wrap gap-2.5 pt-2">
          <M3Button
            size="m"
            :toggle="true"
            :selected="mockState.currentView === 'empty'"
            :variant="mockState.currentView === 'empty' ? 'filled' : 'tonal'"
            icon="crop_square"
            @click="setMockView('empty')"
          >
            {{ t('developer.previewEmpty') }}
          </M3Button>

          <M3Button
            size="m"
            :toggle="true"
            :selected="mockState.currentView === 'drop'"
            :variant="mockState.currentView === 'drop' ? 'filled' : 'tonal'"
            icon="cloud_upload"
            @click="setMockView('drop')"
          >
            {{ t('developer.previewDrop') }}
          </M3Button>

          <M3Button
            size="m"
            :toggle="true"
            :selected="mockState.currentView === 'indexing'"
            :variant="mockState.currentView === 'indexing' ? 'filled' : 'tonal'"
            icon="manage_search"
            @click="setMockView('indexing')"
          >
            {{ t('developer.previewIndexing') }}
          </M3Button>

          <M3Button
            size="m"
            :toggle="true"
            :selected="mockState.currentView === 'album'"
            :variant="mockState.currentView === 'album' ? 'filled' : 'tonal'"
            icon="folder_special"
            @click="setMockView('album')"
          >
            {{ t('developer.previewAlbum') }}
          </M3Button>

          <M3Button
            size="m"
            :toggle="true"
            :selected="mockState.currentView === 'uploading'"
            :variant="mockState.currentView === 'uploading' ? 'filled' : 'tonal'"
            icon="sync"
            @click="setMockView('uploading')"
          >
            {{ t('developer.previewUploading') }}
          </M3Button>

          <M3Button
            size="m"
            :toggle="true"
            :selected="mockState.currentView === 'results'"
            :variant="mockState.currentView === 'results' ? 'filled' : 'tonal'"
            icon="check_circle"
            @click="setMockView('results')"
          >
            {{ t('developer.previewResults') }}
          </M3Button>
        </div>
      </div>

      <!-- Desktop Notifications Test Card -->
      <div class="rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container)] p-6 flex flex-col gap-4">
        <div class="flex flex-col sm:flex-row sm:items-center justify-between gap-4">
          <div class="flex flex-col gap-1">
            <h2 class="m3-headline-small text-[var(--md-sys-color-on-surface)] flex items-center gap-2">
              <M3Icon name="notifications" :size="20" class="text-[var(--md-sys-color-primary)]" />
              {{ t('developer.notificationsTitle') }}
            </h2>
            <p class="m3-body-medium">
              {{ t('developer.notificationsSubtitle') }}
            </p>
          </div>

          <div class="flex flex-wrap items-center gap-4">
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
      <div class="rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container)] p-4 sm:p-5 flex flex-col gap-4">
        <div class="flex flex-col gap-1">
          <h2 class="m3-headline-small text-[var(--md-sys-color-on-surface)] flex items-center gap-2">
            <M3Icon name="gpp_maybe" :size="20" class="text-[var(--md-sys-color-tertiary)]" />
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
      <div class="rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container)] p-4 sm:p-5 flex flex-col gap-4 flex-1 min-h-0">
        <!-- Controls Bar -->
        <div class="flex flex-col sm:flex-row sm:items-center justify-between gap-3">
          <!-- Level Filters -->
          <div class="flex items-center gap-1.5 p-1 rounded-[var(--md-sys-shape-corner-full)] bg-[var(--md-sys-color-surface-container-low)]">
            <M3Button
              v-for="lvl in (['ALL', 'INFO', 'WARN', 'ERROR'] as const)"
              :key="lvl"
              size="xs"
              :toggle="true"
              :selected="logLevel === lvl"
              :variant="logLevel === lvl ? 'filled' : 'text'"
              @click="logLevel = lvl"
            >
              {{ lvl }}
            </M3Button>
          </div>

          <div class="flex flex-wrap items-center gap-2 min-w-0">
            <M3TextField
              id="dev-log-search"
              v-model="searchQuery"
              :placeholder="t('developer.searchPlaceholder')"
              variant="outlined"
              leading-icon="search"
              class="w-full sm:w-48 md:w-56"
            />

            <div class="flex flex-wrap items-center gap-2 shrink-0">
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
            </div>
          </div>
        </div>

        <!-- Log Stream List -->
        <div class="flex flex-col gap-1.5 overflow-y-auto max-h-[550px] rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container-low)] p-3 m3-mono m3-body-medium flex-1 min-h-0">
          <div
            v-for="(entry, index) in filteredLogs"
            :key="`${entry.timestamp}-${index}`"
            class="flex items-start gap-2.5 p-2 rounded-[var(--md-sys-shape-corner-small)] hover:bg-[var(--md-sys-color-surface-container-high)]/60 transition-colors duration-[var(--md-sys-motion-duration-effects-fast)] ease-[var(--md-sys-motion-easing-fast-effects)]"
          >
            <span class="m3-label-small text-[var(--md-sys-color-on-surface-variant)]/70 tabular-nums shrink-0 mt-0.5">
              {{ new Date(entry.timestamp).toLocaleTimeString() }}
            </span>

            <span
              class="rounded-[var(--md-sys-shape-corner-extra-small)] px-1.5 py-0.2 m3-badge-label shrink-0 mt-0.5"
              :class="{
                'bg-[var(--md-sys-color-primary-container)] text-[var(--md-sys-color-on-primary-container)]': entry.level === 'INFO',
                'bg-[var(--md-sys-color-tertiary-container)] text-[var(--md-sys-color-on-tertiary-container)]': entry.level === 'WARN',
                'bg-[var(--md-sys-color-error-container)] text-[var(--md-sys-color-on-error-container)]': entry.level === 'ERROR',
              }"
            >
              {{ entry.level }}
            </span>

            <span class="rounded-[var(--md-sys-shape-corner-extra-small)] bg-[var(--md-sys-color-surface-container-high)] px-1.5 py-0.2 m3-badge-label text-[var(--md-sys-color-on-surface-variant)] shrink-0 mt-0.5">
              {{ entry.category || 'App' }}
            </span>

            <div class="flex flex-col min-w-0 flex-1">
              <span v-if="entry.fileName" class="m3-title-medium text-[var(--md-sys-color-on-surface)] truncate">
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
        <h2 class="m3-headline-small text-[var(--md-sys-color-on-surface)] flex items-center gap-2">
          <M3Icon name="tune" :size="20" class="text-[var(--md-sys-color-primary)]" />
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
                  flag === 'noripple' ? t('developer.flagNoripple') :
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
  </div>
</template>
