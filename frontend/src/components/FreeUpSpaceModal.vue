<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { ConfigManager } from '../../bindings/app/core'
import type {
  FreeUpSpaceResult,
  ReclaimableFile,
  ReclaimableSpaceScan,
} from '../types/cache'
import M3Button from './ui/M3Button.vue'
import M3ButtonGroup from './ui/M3ButtonGroup.vue'
import M3Checkbox from './ui/M3Checkbox.vue'
import M3Icon from './ui/M3Icon.vue'
import M3IconButton from './ui/M3IconButton.vue'
import M3LoadingIndicator from './ui/M3LoadingIndicator.vue'
import M3Shape from './ui/M3Shape.vue'
import { useDialogFocusTrap } from '../utils/useDialogFocusTrap'

interface FreeUpSpaceConfigApi {
  ScanReclaimableSpace(
    folderPath: string,
    accountEmail: string,
    includeSubfolders: boolean,
  ): Promise<ReclaimableSpaceScan>
  FreeUpSpace(
    paths: string[],
    accountEmail: string,
    folderPath: string,
  ): Promise<FreeUpSpaceResult>
}

const cacheApi = ConfigManager as unknown as FreeUpSpaceConfigApi

const { t } = useI18n()

const props = defineProps<{
  modelValue: boolean
  folderPath: string
  accountEmail: string
  includeSubfolders: boolean
}>()

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void
  (e: 'completed', result: FreeUpSpaceResult): void
}>()

const dialogCardRef = ref<HTMLElement | null>(null)
useDialogFocusTrap(() => props.modelValue, dialogCardRef, {
  onEscape: close,
})

const isScanning = ref(false)
const scanError = ref<string | null>(null)
const scan = ref<ReclaimableSpaceScan | null>(null)
const selectedPaths = ref<Set<string>>(new Set())
const isMoving = ref(false)
const actionError = ref<string | null>(null)
const result = ref<FreeUpSpaceResult | null>(null)

let scanSeq = 0

const folderBasename = computed(() => {
  const cleaned = (props.folderPath || '').replace(/[/\\]+$/, '')
  if (!cleaned) return ''
  return cleaned.split(/[/\\]/).pop() || cleaned
})

const files = computed<ReclaimableFile[]>(() => scan.value?.files ?? [])

const selectedCount = computed(() => selectedPaths.value.size)

const allSelected = computed(() => {
  return files.value.length > 0 && selectedPaths.value.size === files.value.length
})

const someSelected = computed(() => {
  return selectedPaths.value.size > 0 && selectedPaths.value.size < files.value.length
})

const selectedBytes = computed(() => {
  let total = 0
  for (const file of files.value) {
    if (selectedPaths.value.has(file.path)) {
      total += file.sizeBytes || 0
    }
  }
  return total
})

function close() {
  if (isMoving.value) return
  emit('update:modelValue', false)
}

function formatBytes(bytes: number, decimals = 1): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B'
  const k = 1024
  const sizes = ['B', 'KB', 'MB', 'GB', 'TB']
  const i = Math.min(sizes.length - 1, Math.floor(Math.log(bytes) / Math.log(k)))
  return `${parseFloat((bytes / Math.pow(k, i)).toFixed(decimals))} ${sizes[i]}`
}

function relativeFilePath(fullPath: string): string {
  const base = (scan.value?.folderPath || props.folderPath || '').replace(/[/\\]+$/, '')
  if (!base) return fullPath
  const normalizedFull = fullPath.replace(/\\/g, '/')
  const normalizedBase = base.replace(/\\/g, '/')
  if (normalizedFull.toLowerCase().startsWith(`${normalizedBase.toLowerCase()}/`)) {
    return fullPath.slice(base.length + 1)
  }
  return fullPath
}

function setFileSelected(path: string, selected: boolean) {
  if (isMoving.value) return
  const next = new Set(selectedPaths.value)
  if (selected) {
    next.add(path)
  } else {
    next.delete(path)
  }
  selectedPaths.value = next
}

function toggleFile(path: string) {
  setFileSelected(path, !selectedPaths.value.has(path))
}

function setAllSelected(selected: boolean) {
  if (isMoving.value || files.value.length === 0) return
  if (selected) {
    selectedPaths.value = new Set(files.value.map((f) => f.path))
  } else {
    selectedPaths.value = new Set()
  }
}

async function runScan() {
  if (!props.modelValue) return
  const seq = ++scanSeq
  isScanning.value = true
  scanError.value = null
  actionError.value = null
  scan.value = null
  result.value = null
  selectedPaths.value = new Set()

  try {
    const res = await cacheApi.ScanReclaimableSpace(
      props.folderPath,
      props.accountEmail,
      props.includeSubfolders,
    )
    if (seq !== scanSeq || !props.modelValue) return

    const safeFiles = Array.isArray(res?.files) ? res.files : []
    scan.value = {
      folderPath: res?.folderPath ?? props.folderPath,
      accountEmail: res?.accountEmail ?? props.accountEmail,
      files: safeFiles,
      totalBytes: Number.isFinite(res?.totalBytes) ? res.totalBytes : 0,
      skippedUnverified: Number.isFinite(res?.skippedUnverified) ? res.skippedUnverified : 0,
    }
    selectedPaths.value = new Set(safeFiles.map((f) => f.path))
  } catch (err) {
    if (seq !== scanSeq || !props.modelValue) return
    scanError.value = err instanceof Error ? err.message : String(err)
  } finally {
    if (seq === scanSeq || !props.modelValue) {
      isScanning.value = false
    }
  }
}

async function moveSelectedToTrash() {
  if (!scan.value || selectedPaths.value.size === 0 || isMoving.value) return
  const orderedPaths = scan.value.files
    .filter((f) => selectedPaths.value.has(f.path))
    .map((f) => f.path)
  if (orderedPaths.length === 0) return

  isMoving.value = true
  actionError.value = null

  try {
    const res = await cacheApi.FreeUpSpace(
      orderedPaths,
      props.accountEmail,
      props.folderPath,
    )
    const normalized: FreeUpSpaceResult = {
      trashedCount: Number.isFinite(res?.trashedCount) ? res.trashedCount : 0,
      freedBytes: Number.isFinite(res?.freedBytes) ? res.freedBytes : 0,
      skippedCount: Number.isFinite(res?.skippedCount) ? res.skippedCount : 0,
      errors: Array.isArray(res?.errors) ? res.errors : [],
    }
    result.value = normalized
    emit('completed', normalized)
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err)
  } finally {
    isMoving.value = false
  }
}

watch(
  () => [props.modelValue, props.folderPath, props.accountEmail, props.includeSubfolders] as const,
  ([open]) => {
    if (!open) {
      scanSeq += 1
      isScanning.value = false
      return
    }
    void runScan()
  },
  { immediate: true },
)

onUnmounted(() => {
  scanSeq += 1
})
</script>

<template>
  <Teleport to="body">
    <Transition name="m3-dialog-modal">
      <div
        v-if="modelValue"
        class="m3-dialog-wrapper fixed inset-0 z-50 grid place-items-center p-4 max-sm:p-0 select-none overflow-y-auto"
        style="--wails-draggable: none"
        @click.self="close"
      >
        <div
          ref="dialogCardRef"
          tabindex="-1"
          class="m3-dialog-card m3-dialog-capped m3-dialog-fullscreen-compact relative flex flex-col w-full max-w-2xl max-h-[85vh] max-sm:h-[100dvh] max-sm:max-h-[100dvh] max-sm:max-w-none max-sm:rounded-none rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container-high)] overflow-hidden select-none outline-none focus-visible:outline-[3px] focus-visible:outline-[var(--md-sys-color-primary)]"
          role="dialog"
          aria-modal="true"
          aria-labelledby="free-up-space-title"
        >
          <!-- M3E Header -->
          <div class="flex items-start justify-between gap-3 px-4 sm:px-6 pt-5 pb-4 shrink-0">
            <div class="flex items-center gap-3.5 min-w-0">
              <M3Shape
                name="clam-shell"
                :size="48"
                tone="tertiary"
              >
                <M3Icon
                  name="delete_sweep"
                  :filled="true"
                  :size="24"
                />
              </M3Shape>
              <div class="flex flex-col min-w-0">
                <h2
                  id="free-up-space-title"
                  class="m3-headline-small text-[var(--md-sys-color-on-surface)] truncate"
                >
                  {{ t('freeUpSpace.title') }}
                </h2>
                <div class="flex flex-wrap items-center gap-2 mt-1 min-w-0">
                  <span
                    v-if="folderBasename"
                    data-freeup-folder-pill="true"
                    class="rounded-full bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)] px-2.5 py-0.5 m3-label-medium truncate max-w-[260px]"
                    :title="folderPath"
                  >
                    {{ folderBasename }}
                  </span>
                  <span
                    v-if="accountEmail"
                    class="m3-body-medium text-[var(--md-sys-color-on-surface-variant)] truncate max-w-full"
                    :title="accountEmail"
                  >
                    {{ accountEmail }}
                  </span>
                </div>
              </div>
            </div>

            <M3IconButton
              icon="close"
              variant="standard"
              size="s"
              :disabled="isMoving"
              :aria-label="t('freeUpSpace.close')"
              class="shrink-0"
              @click="close"
            />
          </div>

          <!-- Safe-Trash Reassurance Callout -->
          <div class="px-4 sm:px-6 pb-3 shrink-0">
            <div
              data-freeup-safe-callout="true"
              class="flex items-start gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)] px-4 py-3.5"
            >
              <M3Icon
                name="recycling"
                :filled="true"
                :size="20"
                class="shrink-0 mt-0.5"
              />
              <div class="flex flex-col gap-0.5 min-w-0">
                <span class="m3-label-large">
                  {{ t('freeUpSpace.safeTrashTitle') }}
                </span>
                <p class="m3-body-medium leading-snug !text-[var(--md-sys-color-on-secondary-container)]">
                  {{ t('freeUpSpace.safeTrashDesc') }}
                </p>
              </div>
            </div>
          </div>

          <!-- Scrollable Content Body -->
          <div class="m3-dialog-body flex-1 min-h-0 px-4 sm:px-6 py-2 overflow-y-auto flex flex-col gap-4">
            <!-- Scanning State -->
            <div
              v-if="isScanning"
              data-freeup-loading="true"
              class="flex flex-col items-center justify-center gap-3 py-12 text-[var(--md-sys-color-on-surface-variant)]"
            >
              <M3LoadingIndicator
                size="md"
                :label="t('freeUpSpace.scanning')"
              />
              <span class="m3-body-medium">{{ t('freeUpSpace.scanning') }}</span>
            </div>

            <!-- Scan Error State -->
            <div
              v-else-if="scanError"
              data-freeup-scan-error="true"
              class="flex flex-col items-center text-center gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-error-container)] text-[var(--md-sys-color-on-error-container)] p-6"
            >
              <M3Icon
                name="error"
                :filled="true"
                :size="28"
              />
              <p class="m3-body-medium break-words max-w-md">
                {{ t('freeUpSpace.scanError') }}: {{ scanError }}
              </p>
              <M3Button
                variant="tonal"
                destructive
                size="s"
                icon="refresh"
                @click="runScan"
              >
                {{ t('freeUpSpace.retry') }}
              </M3Button>
            </div>

            <!-- Completion Result View -->
            <div
              v-else-if="result !== null"
              data-freeup-result="true"
              class="flex flex-col gap-4 py-2"
            >
              <div class="flex flex-col items-center text-center gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] p-6">
                <M3Shape
                  name="sunny"
                  :size="56"
                  :tone="result.trashedCount === 0 && result.errors.length > 0 ? 'error' : 'success'"
                >
                  <M3Icon
                    :name="result.trashedCount === 0 && result.errors.length > 0 ? 'warning' : 'check_circle'"
                    :filled="true"
                    :size="28"
                  />
                </M3Shape>
                <div class="flex flex-col gap-1">
                  <h3 class="m3-title-large text-[var(--md-sys-color-on-surface)]">
                    {{ result.errors.length > 0 ? t('freeUpSpace.resultPartialTitle') : t('freeUpSpace.resultTitle') }}
                  </h3>
                  <p class="m3-body-medium text-[var(--md-sys-color-on-surface-variant)]">
                    {{ t('freeUpSpace.resultSubtitle', { count: result.trashedCount, bytes: formatBytes(result.freedBytes) }) }}
                  </p>
                  <p
                    v-if="result.skippedCount > 0"
                    class="m3-body-small text-[var(--md-sys-color-on-surface-variant)]"
                  >
                    {{ t('freeUpSpace.resultSkipped', { count: result.skippedCount }) }}
                  </p>
                </div>
              </div>

              <!-- Errors Callout -->
              <div
                v-if="result.errors.length > 0"
                data-freeup-result-errors="true"
                class="flex flex-col gap-2 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-error-container)] text-[var(--md-sys-color-on-error-container)] px-4 py-3.5"
              >
                <div class="flex items-center gap-2">
                  <M3Icon
                    name="error"
                    :filled="true"
                    :size="20"
                  />
                  <span class="m3-label-large">
                    {{ t('freeUpSpace.resultErrorsTitle', { count: result.errors.length }) }}
                  </span>
                </div>
                <ul class="flex flex-col gap-1 m3-body-small font-mono pl-1">
                  <li
                    v-for="(errMsg, idx) in result.errors"
                    :key="idx"
                    class="break-words"
                  >
                    {{ errMsg }}
                  </li>
                </ul>
              </div>
            </div>

            <!-- Empty Reclaimable State -->
            <div
              v-else-if="scan && files.length === 0"
              data-freeup-empty="true"
              class="flex flex-col items-center text-center gap-3 py-10 px-4"
            >
              <M3Shape
                name="bun"
                :size="56"
                tone="surface-high"
              >
                <M3Icon
                  name="verified_user"
                  :filled="true"
                  :size="28"
                />
              </M3Shape>
              <div class="flex flex-col gap-1 max-w-md">
                <h3 class="m3-title-medium text-[var(--md-sys-color-on-surface)]">
                  {{ t('freeUpSpace.emptyTitle') }}
                </h3>
                <p class="m3-body-medium text-[var(--md-sys-color-on-surface-variant)]">
                  {{ t('freeUpSpace.emptyDesc') }}
                </p>
                <p
                  v-if="scan.skippedUnverified > 0"
                  class="m3-body-small text-[var(--md-sys-color-on-surface-variant)] mt-1"
                >
                  {{ t('freeUpSpace.emptySkippedNote', { count: scan.skippedUnverified }) }}
                </p>
              </div>
            </div>

            <!-- Reclaimable Files List + Stats -->
            <template v-else-if="scan">
              <!-- Summary Stats -->
              <div
                data-freeup-stats="true"
                class="grid gap-2 shrink-0"
                :class="scan.skippedUnverified > 0 ? 'grid-cols-1 sm:grid-cols-3' : 'grid-cols-1 sm:grid-cols-2'"
              >
                <div class="rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] px-4 py-3 flex flex-col gap-0.5">
                  <span class="m3-label-medium text-[var(--md-sys-color-on-surface-variant)]">
                    {{ t('freeUpSpace.reclaimableFilesStat') }}
                  </span>
                  <span class="m3-title-large text-[var(--md-sys-color-on-surface)] tabular-nums">
                    {{ selectedCount }} / {{ files.length }}
                  </span>
                </div>

                <div class="rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-tertiary-container)] text-[var(--md-sys-color-on-tertiary-container)] px-4 py-3 flex flex-col gap-0.5">
                  <span class="m3-label-medium">
                    {{ t('freeUpSpace.reclaimableSizeStat') }}
                  </span>
                  <span class="m3-title-large tabular-nums">
                    {{ formatBytes(selectedBytes) }}
                  </span>
                </div>

                <div
                  v-if="scan.skippedUnverified > 0"
                  data-freeup-skipped-stat="true"
                  class="rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] px-4 py-3 flex flex-col gap-0.5"
                >
                  <span class="m3-label-medium text-[var(--md-sys-color-on-surface-variant)]">
                    {{ t('freeUpSpace.skippedUnverifiedStat') }}
                  </span>
                  <span class="m3-title-large text-[var(--md-sys-color-on-surface)] tabular-nums">
                    {{ scan.skippedUnverified }}
                  </span>
                </div>
              </div>

              <!-- Action Error Banner -->
              <div
                v-if="actionError"
                class="flex items-start gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-error-container)] text-[var(--md-sys-color-on-error-container)] px-4 py-3 shrink-0"
              >
                <M3Icon
                  name="error"
                  :filled="true"
                  :size="20"
                  class="shrink-0 mt-0.5"
                />
                <span class="m3-body-medium min-w-0 break-words">
                  {{ t('freeUpSpace.actionError') }}: {{ actionError }}
                </span>
              </div>

              <!-- Selection Header Bar -->
              <div class="flex items-center justify-between gap-2 px-1 shrink-0">
                <span class="m3-label-medium text-[var(--md-sys-color-on-surface-variant)] tabular-nums">
                  {{ t('freeUpSpace.selectedSummary', { selected: selectedCount, total: files.length }) }}
                </span>
                <label class="inline-flex items-center gap-1 cursor-pointer select-none">
                  <M3Checkbox
                    :model-value="allSelected"
                    :indeterminate="someSelected"
                    :disabled="isMoving"
                    :aria-label="allSelected ? t('freeUpSpace.deselectAll') : t('freeUpSpace.selectAll')"
                    data-freeup-toggle-all="true"
                    @update:model-value="setAllSelected"
                  />
                  <span class="m3-label-large text-[var(--md-sys-color-primary)] pr-1">
                    {{ allSelected ? t('freeUpSpace.deselectAll') : t('freeUpSpace.selectAll') }}
                  </span>
                </label>
              </div>

              <!-- Selectable Segmented List -->
              <div class="flex flex-col gap-1 pb-2">
                <div
                  v-for="(file, idx) in files"
                  :key="file.path"
                  data-freeup-file-row="true"
                  class="m3-freeup-row flex items-center justify-between gap-3 w-full min-h-12 pl-1.5 pr-3.5 py-2 text-left cursor-pointer"
                  :class="[
                    selectedPaths.has(file.path)
                      ? 'bg-[var(--md-sys-color-surface-container-highest)]'
                      : 'bg-[var(--md-sys-color-surface-container)] hover:bg-[var(--md-sys-color-surface-container-highest)]',
                    files.length === 1
                      ? 'rounded-[var(--md-sys-shape-corner-medium)]'
                      : idx === 0
                        ? 'rounded-t-[var(--md-sys-shape-corner-medium)] rounded-b-[var(--md-sys-shape-corner-extra-small)]'
                        : idx === files.length - 1
                          ? 'rounded-t-[var(--md-sys-shape-corner-extra-small)] rounded-b-[var(--md-sys-shape-corner-medium)]'
                          : 'rounded-[var(--md-sys-shape-corner-extra-small)]',
                  ]"
                  @click="toggleFile(file.path)"
                >
                  <div class="flex items-center gap-1.5 min-w-0 flex-1">
                    <M3Checkbox
                      :model-value="selectedPaths.has(file.path)"
                      :disabled="isMoving"
                      :aria-label="file.fileName"
                      @click.stop
                      @update:model-value="setFileSelected(file.path, $event)"
                    />
                    <div class="flex flex-col min-w-0 flex-1">
                      <span
                        class="m3-title-medium text-[var(--md-sys-color-on-surface)] truncate"
                        :title="file.fileName"
                      >
                        {{ file.fileName }}
                      </span>
                      <span
                        class="m3-body-small text-[var(--md-sys-color-on-surface-variant)] truncate font-mono"
                        :title="file.path"
                      >
                        {{ relativeFilePath(file.path) }}
                      </span>
                    </div>
                  </div>
                  <span class="rounded-full bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)] px-2.5 py-0.5 m3-label-medium tabular-nums shrink-0">
                    {{ formatBytes(file.sizeBytes) }}
                  </span>
                </div>
              </div>
            </template>
          </div>

          <!-- Footer -->
          <div class="px-4 sm:px-6 py-4 bg-[var(--md-sys-color-surface-container)] flex flex-wrap items-center justify-end gap-2 shrink-0">
            <M3ButtonGroup>
              <template v-if="result !== null || (!isScanning && files.length === 0)">
                <M3Button
                  variant="filled"
                  size="s"
                  @click="close"
                >
                  {{ t('freeUpSpace.done') }}
                </M3Button>
              </template>
              <template v-else>
                <M3Button
                  variant="text"
                  size="s"
                  :disabled="isMoving"
                  @click="close"
                >
                  {{ t('freeUpSpace.cancel') }}
                </M3Button>
                <M3Button
                  v-if="!isScanning && !scanError && files.length > 0"
                  variant="filled"
                  size="m"
                  icon="delete_sweep"
                  :loading="isMoving"
                  :disabled="selectedCount === 0 || isMoving"
                  data-freeup-confirm="true"
                  @click="moveSelectedToTrash"
                >
                  {{ t('freeUpSpace.moveToTrash', { count: selectedCount }) }}
                </M3Button>
              </template>
            </M3ButtonGroup>
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.m3-freeup-row {
  transition: background-color var(--md-sys-motion-effects-fast);
}
</style>
