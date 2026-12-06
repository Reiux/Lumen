<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { toast } from 'vue-sonner'
import { Browser, Events } from '@wailsio/runtime'
import { ConfigManager } from '../../bindings/app/core'
import type { UpdateInfo } from '../../bindings/app/core/models'
import type {
  DownloadedUpdateInfo,
  UpdateDownloadProgress,
  UpdateReleaseInfo,
} from '../types/updater'
import { hasTauri } from '../tauri-compat/wails-runtime'
import { isSafeHttpUrl } from '../utils/markdown'
import M3Button from './ui/M3Button.vue'
import M3ButtonGroup from './ui/M3ButtonGroup.vue'
import M3Icon from './ui/M3Icon.vue'
import M3IconButton from './ui/M3IconButton.vue'
import M3LoadingIndicator from './ui/M3LoadingIndicator.vue'
import M3Markdown from './ui/M3Markdown.vue'
import M3Shape from './ui/M3Shape.vue'
import M3WavyProgress from './ui/M3WavyProgress.vue'
import { useDialogFocusTrap } from '../utils/useDialogFocusTrap'

type UpdaterState = 'idle' | 'downloading' | 'verifying' | 'verified' | 'error'

const { t } = useI18n()

const props = defineProps<{
  modelValue: boolean
  updateInfo: UpdateInfo | null
}>()

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void
}>()

const dialogCardRef = ref<HTMLElement | null>(null)
const updaterState = ref<UpdaterState>('idle')
const isInstalling = ref(false)
const installCompleted = ref(false)
const isCancelling = ref(false)

useDialogFocusTrap(() => Boolean(props.modelValue && props.updateInfo), dialogCardRef, {
  onEscape: handleBackdropOrEscape,
})

const releaseInfo = ref<UpdateReleaseInfo | null>(null)
const notes = ref('')
const isLoadingNotes = ref(false)
const lastFetchedVersion = ref('')

// Progress & verification state
const downloadPercent = ref(0)
const downloadedBytes = ref(0)
const totalBytes = ref(0)
const downloadAssetName = ref('')
const verifiedInfo = ref<DownloadedUpdateInfo | null>(null)
const errorMessage = ref('')
const installNotice = ref('')

let unlistenProgress: (() => void) | null = null

function attachProgressListener() {
  if (unlistenProgress) return
  unlistenProgress = Events.On('updater:progress', (ev: { data: UpdateDownloadProgress }) => {
    const p = ev?.data
    if (!p) return
    if (p.assetName) downloadAssetName.value = p.assetName
    if (typeof p.downloadedBytes === 'number') downloadedBytes.value = p.downloadedBytes
    if (typeof p.totalBytes === 'number') totalBytes.value = p.totalBytes
    if (typeof p.percent === 'number') downloadPercent.value = Math.round(p.percent)

    if (p.phase === 'verifying') {
      updaterState.value = 'verifying'
    } else if (p.phase === 'downloading') {
      updaterState.value = 'downloading'
    }
  })
}

function detachProgressListener() {
  if (unlistenProgress) {
    unlistenProgress()
    unlistenProgress = null
  }
}

function formatMegabytes(bytes: number): string {
  if (!bytes || bytes <= 0) return '0.0 MB'
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`
}

const canInAppInstall = computed(() => {
  return Boolean(releaseInfo.value?.checksumAvailable && releaseInfo.value?.assetName)
})

const verifiedDigestPreview = computed(() => {
  const hash = verifiedInfo.value?.sha256 || ''
  if (!hash) return ''
  if (hash.length <= 20) return hash
  return `${hash.slice(0, 12)}…${hash.slice(-8)}`
})

const effectiveReleaseNotes = computed(() => {
  return (
    notes.value ||
    releaseInfo.value?.releaseNotes ||
    props.updateInfo?.releaseNotes ||
    t('updater.noNotes')
  )
})

const effectivePublishedAt = computed(() => {
  return releaseInfo.value?.publishedAt || props.updateInfo?.publishedAt || ''
})

const effectiveReleaseUrl = computed(() => {
  return releaseInfo.value?.releaseUrl || props.updateInfo?.releaseUrl || ''
})

function resetTransientState() {
  updaterState.value = 'idle'
  isInstalling.value = false
  installCompleted.value = false
  isCancelling.value = false
  downloadPercent.value = 0
  downloadedBytes.value = 0
  totalBytes.value = 0
  downloadAssetName.value = ''
  verifiedInfo.value = null
  errorMessage.value = ''
  installNotice.value = ''
}

watch(
  () => [props.modelValue, props.updateInfo] as const,
  async ([open, info]) => {
    if (!open) {
      detachProgressListener()
      if (installCompleted.value) {
        resetTransientState()
      }
      return
    }
    attachProgressListener()
    if (!info || typeof info !== 'object' || !('latestVersion' in info)) return

    const update = info as UpdateInfo
    const requestedVersion = update.latestVersion || ''
    if (!requestedVersion) return

    if (requestedVersion !== lastFetchedVersion.value) {
      resetTransientState()
      releaseInfo.value = null
      notes.value = update.releaseNotes || ''
      isLoadingNotes.value = true

      try {
        const fetchedInfo = await ConfigManager.GetUpdateReleaseInfo(requestedVersion)
        if (!props.modelValue || props.updateInfo?.latestVersion !== requestedVersion) return
        if (fetchedInfo && typeof fetchedInfo === 'object') {
          releaseInfo.value = fetchedInfo
          if (fetchedInfo.releaseNotes) {
            notes.value = fetchedInfo.releaseNotes
          }
        }
        lastFetchedVersion.value = requestedVersion
      } catch {
        // Fallback to GetReleaseNotes if GetUpdateReleaseInfo fails
        if (!notes.value) {
          try {
            const fallbackNotes = await ConfigManager.GetReleaseNotes(requestedVersion)
            if (!props.modelValue || props.updateInfo?.latestVersion !== requestedVersion) return
            if (fallbackNotes) {
              notes.value = fallbackNotes
            }
            lastFetchedVersion.value = requestedVersion
          } catch (err: unknown) {
            if (!props.modelValue || props.updateInfo?.latestVersion !== requestedVersion) return
            const msg = err instanceof Error ? err.message : String(err)
            notes.value = msg || t('updater.notesLoadFailed')
          }
        }
      } finally {
        if (props.updateInfo?.latestVersion === requestedVersion || !props.modelValue) {
          isLoadingNotes.value = false
        }
      }
    }
  },
  { immediate: true },
)

onUnmounted(() => {
  detachProgressListener()
})

async function handleBackdropOrEscape() {
  if (isInstalling.value) return
  if (updaterState.value === 'downloading' || updaterState.value === 'verifying') {
    await cancelDownload()
    return
  }
  close()
}

function close() {
  if (isInstalling.value) return
  emit('update:modelValue', false)
}

async function startDownload() {
  const tag = releaseInfo.value?.tag || props.updateInfo?.latestVersion || ''
  if (!tag) return

  updaterState.value = 'downloading'
  installCompleted.value = false
  isCancelling.value = false
  errorMessage.value = ''
  installNotice.value = ''
  downloadPercent.value = 0
  downloadedBytes.value = 0
  totalBytes.value = releaseInfo.value?.assetSize || 0
  downloadAssetName.value = releaseInfo.value?.assetName || ''

  try {
    const info = await ConfigManager.DownloadUpdate(tag)
    if (!props.modelValue) return
    verifiedInfo.value = info
    downloadPercent.value = 100
    updaterState.value = 'verified'
  } catch (err) {
    if (!props.modelValue) return
    const msg = err instanceof Error ? err.message : String(err)
    if (isCancelling.value || msg.toLowerCase().includes('cancel')) {
      resetTransientState()
    } else {
      errorMessage.value = msg
      updaterState.value = 'error'
    }
  } finally {
    isCancelling.value = false
  }
}

async function cancelDownload() {
  if (isCancelling.value) return
  isCancelling.value = true
  try {
    await ConfigManager.CancelUpdateDownload()
  } catch (err) {
    console.error('Failed to cancel update download:', err)
  }
}

async function installAndRestart() {
  if (isInstalling.value || installCompleted.value) return
  isInstalling.value = true
  errorMessage.value = ''
  try {
    const res = await ConfigManager.InstallDownloadedUpdate()
    if (!res.shouldExit) {
      installCompleted.value = true
    }
    if (res.action === 'opened_package' || res.action === 'revealed_in_folder') {
      installNotice.value = res.message || t('updater.installReadyNotice', { path: res.targetPath })
      toast.success(installNotice.value)
    } else if (res.message) {
      installNotice.value = res.message
      toast.success(res.message)
    }
  } catch (err) {
    errorMessage.value = err instanceof Error ? err.message : String(err)
    updaterState.value = 'error'
  } finally {
    isInstalling.value = false
  }
}

function openDownload() {
  const url = effectiveReleaseUrl.value
  close()
  if (url && isSafeHttpUrl(url)) {
    Browser.OpenURL(url).catch(() => {
      if (!hasTauri()) {
        window.open(url, '_blank', 'noopener,noreferrer')
      }
    })
  }
}
</script>

<template>
  <Teleport to="body">
    <Transition name="m3-dialog-modal">
      <div
        v-if="modelValue && updateInfo"
        class="m3-dialog-wrapper fixed inset-0 z-50 grid place-items-center p-4 max-sm:p-0 select-none overflow-y-auto"
        style="--wails-draggable: none"
        @click.self="handleBackdropOrEscape"
      >
        <div
          ref="dialogCardRef"
          tabindex="-1"
          class="m3-dialog-card m3-dialog-capped m3-dialog-fullscreen-compact max-sm:h-[100dvh] max-sm:max-h-[100dvh] max-sm:max-w-none max-sm:rounded-none relative flex flex-col w-full max-w-xl rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container-high)] overflow-hidden select-none outline-none focus-visible:outline-[3px] focus-visible:outline-[var(--md-sys-color-primary)]"
          role="dialog"
          aria-modal="true"
          aria-labelledby="update-modal-title"
        >
          <!-- M3E Header -->
          <div class="flex items-start justify-between gap-3 px-6 pt-6 pb-4 shrink-0">
            <div class="flex items-center gap-3.5 min-w-0">
              <M3Shape
                name="soft-burst"
                :size="48"
                tone="primary"
              >
                <M3Icon
                  name="system_update"
                  :filled="true"
                  :size="24"
                />
              </M3Shape>
              <div class="flex flex-col min-w-0">
                <h2
                  id="update-modal-title"
                  class="m3-headline-small text-[var(--md-sys-color-on-surface)]"
                >
                  {{ t('updater.newVersion') }}
                </h2>
                <div class="flex flex-wrap items-center gap-2 mt-1 m3-body-medium text-[var(--md-sys-color-on-surface-variant)]">
                  <span>{{ t('updater.currentVersion', { version: updateInfo.currentVersion }) }}</span>
                  <span aria-hidden="true">&rarr;</span>
                  <span class="rounded-full bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)] px-2.5 py-0.5 m3-label-medium">
                    v{{ updateInfo.latestVersion.replace(/^v/i, '') }}
                  </span>
                </div>
              </div>
            </div>

            <M3IconButton
              icon="close"
              variant="standard"
              size="s"
              :disabled="isInstalling"
              :aria-label="t('updater.close')"
              class="shrink-0"
              @click="handleBackdropOrEscape"
            />
          </div>

          <!-- Body -->
          <div class="m3-dialog-body flex-1 min-h-0 px-6 py-2 flex flex-col gap-3 overflow-y-auto">
            <!-- State: Downloading / Verifying -->
            <div
              v-if="updaterState === 'downloading' || updaterState === 'verifying'"
              data-updater-progress="true"
              class="flex flex-col gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] p-5"
            >
              <div class="flex items-center justify-between gap-3">
                <span class="m3-title-medium text-[var(--md-sys-color-on-surface)]">
                  {{ updaterState === 'verifying' ? t('updater.verifyingTitle') : t('updater.downloadingTitle') }}
                </span>
                <span class="m3-label-large tabular-nums text-[var(--md-sys-color-primary)]">
                  {{ downloadPercent }}%
                </span>
              </div>

              <M3WavyProgress
                :value="downloadPercent"
                :max="100"
                :indeterminate="updaterState === 'verifying' || totalBytes === 0"
              />

              <div class="flex flex-wrap items-center justify-between gap-2 m3-body-small text-[var(--md-sys-color-on-surface-variant)]">
                <span class="m3-mono truncate max-w-[260px]">
                  {{ downloadAssetName || releaseInfo?.assetName }}
                </span>
                <span
                  v-if="totalBytes > 0"
                  class="tabular-nums"
                >
                  {{
                    t('updater.bytesProgress', {
                      downloaded: formatMegabytes(downloadedBytes),
                      total: formatMegabytes(totalBytes),
                    })
                  }}
                </span>
              </div>
            </div>

            <!-- State: Verified -->
            <div
              v-else-if="updaterState === 'verified' && verifiedInfo"
              data-updater-verified="true"
              class="flex flex-col gap-2.5 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-tertiary-container)] p-4 text-[var(--md-sys-color-on-tertiary-container)]"
            >
              <div class="flex items-center gap-2.5">
                <M3Icon
                  name="verified_user"
                  :filled="true"
                  :size="22"
                  class="shrink-0 text-[var(--md-sys-color-on-tertiary-container)]"
                />
                <span class="m3-title-medium text-[var(--md-sys-color-on-tertiary-container)]">
                  {{ t('updater.verifiedBadge') }}
                </span>
              </div>
              <p class="m3-body-medium !text-[var(--md-sys-color-on-tertiary-container)] break-words">
                {{
                  t('updater.verifiedSummary', {
                    name: verifiedInfo.assetName,
                    digest: verifiedDigestPreview,
                  })
                }}
              </p>
              <p
                v-if="installNotice"
                class="m3-body-small !text-[var(--md-sys-color-on-tertiary-container)] font-medium"
              >
                {{ installNotice }}
              </p>
            </div>

            <!-- State: Error -->
            <div
              v-else-if="updaterState === 'error'"
              role="alert"
              data-updater-error="true"
              class="flex items-start gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-error-container)] p-4 text-[var(--md-sys-color-on-error-container)]"
            >
              <M3Icon
                name="error"
                :filled="true"
                :size="20"
                class="shrink-0 mt-0.5 text-[var(--md-sys-color-on-error-container)]"
              />
              <p class="m3-body-medium !text-[var(--md-sys-color-on-error-container)] leading-relaxed break-words">
                {{ errorMessage }}
              </p>
            </div>

            <!-- Idle: Package Checksum Badge or Fail-Closed Notice -->
            <template v-if="updaterState === 'idle' && releaseInfo">
              <div
                v-if="canInAppInstall"
                data-updater-package-badge="true"
                class="flex items-center gap-2.5 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] px-4 py-3 text-[var(--md-sys-color-on-surface)]"
              >
                <M3Icon
                  name="verified_user"
                  :filled="true"
                  :size="18"
                  class="shrink-0 text-[var(--md-sys-color-primary)]"
                />
                <span class="m3-body-small text-[var(--md-sys-color-on-surface-variant)] truncate">
                  {{
                    t('updater.packageBadge', {
                      name: releaseInfo.assetName,
                      size: formatMegabytes(releaseInfo.assetSize),
                    })
                  }}
                </span>
              </div>

              <div
                v-else
                data-updater-checksum-missing="true"
                class="flex items-start gap-2.5 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] px-4 py-3 text-[var(--md-sys-color-on-surface-variant)]"
              >
                <M3Icon
                  name="info"
                  :filled="true"
                  :size="18"
                  class="shrink-0 mt-0.5 text-[var(--md-sys-color-primary)]"
                />
                <span class="m3-body-small leading-relaxed">
                  {{ releaseInfo.unsupportedReason || t('updater.checksumUnavailable') }}
                </span>
              </div>
            </template>

            <!-- Release Notes -->
            <div class="flex items-center justify-between px-1 shrink-0">
              <span class="m3-label-large text-[var(--md-sys-color-on-surface-variant)]">
                {{ t('updater.releaseNotes') }}
              </span>
              <span
                v-if="effectivePublishedAt"
                class="m3-body-small text-[var(--md-sys-color-on-surface-variant)]"
              >
                {{ new Date(effectivePublishedAt).toLocaleDateString() }}
              </span>
            </div>

            <div class="rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] p-5">
              <div
                v-if="isLoadingNotes"
                class="flex items-center justify-center gap-3 py-8 text-[var(--md-sys-color-on-surface-variant)]"
              >
                <M3LoadingIndicator size="xs" />
                <span class="m3-body-medium">{{ t('updater.loadingNotes') }}</span>
              </div>
              <M3Markdown
                v-else
                :content="effectiveReleaseNotes"
              />
            </div>
          </div>

          <!-- M3E Footer Actions -->
          <div class="px-6 py-4 bg-[var(--md-sys-color-surface-container)] flex flex-wrap items-center justify-end gap-2 shrink-0">
            <M3ButtonGroup class="flex-wrap justify-end">
              <!-- Downloading / Verifying Actions -->
              <template v-if="updaterState === 'downloading' || updaterState === 'verifying'">
                <M3Button
                  variant="outlined"
                  size="s"
                  icon="close"
                  :disabled="isCancelling"
                  @click="cancelDownload"
                >
                  {{ t('updater.cancelDownload') }}
                </M3Button>
              </template>

              <!-- Verified Actions -->
              <template v-else-if="updaterState === 'verified'">
                <M3Button
                  v-if="!installCompleted"
                  variant="text"
                  size="s"
                  :disabled="isInstalling"
                  @click="close"
                >
                  {{ t('updater.later') }}
                </M3Button>
                <M3Button
                  v-if="installCompleted"
                  variant="filled"
                  size="s"
                  icon="check"
                  @click="close"
                >
                  {{ t('updater.done') }}
                </M3Button>
                <M3Button
                  v-else
                  variant="filled"
                  size="s"
                  icon="restart_alt"
                  :loading="isInstalling"
                  @click="installAndRestart"
                >
                  {{ isInstalling ? t('updater.installing') : t('updater.installRestart') }}
                </M3Button>
              </template>

              <!-- Error Actions -->
              <template v-else-if="updaterState === 'error'">
                <M3Button
                  variant="text"
                  size="s"
                  @click="close"
                >
                  {{ t('updater.later') }}
                </M3Button>
                <M3Button
                  v-if="canInAppInstall"
                  variant="tonal"
                  size="s"
                  icon="refresh"
                  @click="startDownload"
                >
                  {{ t('updater.retryDownload') }}
                </M3Button>
                <M3Button
                  variant="filled"
                  size="s"
                  icon="open_in_new"
                  @click="openDownload"
                >
                  {{ t('updater.downloadManually') }}
                </M3Button>
              </template>

              <!-- Idle Actions -->
              <template v-else>
                <M3Button
                  variant="text"
                  size="s"
                  @click="close"
                >
                  {{ t('updater.later') }}
                </M3Button>
                <template v-if="canInAppInstall">
                  <M3Button
                    variant="tonal"
                    size="s"
                    icon="open_in_new"
                    @click="openDownload"
                  >
                    {{ t('updater.downloadGitHub') }}
                  </M3Button>
                  <M3Button
                    variant="filled"
                    size="s"
                    icon="download"
                    @click="startDownload"
                  >
                    {{ t('updater.downloadInstall') }}
                  </M3Button>
                </template>
                <M3Button
                  v-else
                  variant="filled"
                  size="s"
                  icon="open_in_new"
                  @click="openDownload"
                >
                  {{ t('updater.downloadGitHub') }}
                </M3Button>
              </template>
            </M3ButtonGroup>
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>
