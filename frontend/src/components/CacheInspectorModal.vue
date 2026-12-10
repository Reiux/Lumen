<script setup lang="ts">
import { computed, nextTick, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { ConfigManager } from '../../bindings/app/core'
import type { HashCacheEntry, HashCacheSearchResult } from '../types/cache'
import M3Button from './ui/M3Button.vue'
import M3ButtonGroup from './ui/M3ButtonGroup.vue'
import M3Checkbox from './ui/M3Checkbox.vue'
import M3Icon from './ui/M3Icon.vue'
import M3IconButton from './ui/M3IconButton.vue'
import M3LoadingIndicator from './ui/M3LoadingIndicator.vue'
import M3SearchBar from './ui/M3SearchBar.vue'
import M3Shape from './ui/M3Shape.vue'
import { useDialogFocusTrap } from '../utils/useDialogFocusTrap'

interface CacheInspectorConfigApi {
  SearchHashEntries(
    accountEmail: string,
    query: string,
    limit: number,
    offset: number,
  ): Promise<HashCacheSearchResult>
  DeleteHashEntries(accountEmail: string, sha1B64s: string[]): Promise<number>
  ClearHashCache(): Promise<number>
}

const cacheApi = ConfigManager as unknown as CacheInspectorConfigApi

const PAGE_SIZE = 25
const SEARCH_DEBOUNCE_MS = 250

const { t } = useI18n()

const props = defineProps<{
  modelValue: boolean
  accountEmail: string
}>()

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void
  (e: 'changed'): void
}>()

const dialogCardRef = ref<HTMLElement | null>(null)
useDialogFocusTrap(() => props.modelValue, dialogCardRef, {
  onEscape: close,
})

const searchQuery = ref('')
const entries = ref<HashCacheEntry[]>([])
const totalCount = ref(0)
const page = ref(0)
const isLoading = ref(false)
const loadError = ref<string | null>(null)
const actionError = ref<string | null>(null)
const selectedKeys = ref<Set<string>>(new Set())
const evictingKey = ref<string | null>(null)
const isDeletingSelected = ref(false)
const confirmClearAll = ref(false)
const isClearingAll = ref(false)

let debounceTimer: ReturnType<typeof setTimeout> | null = null
let requestSeq = 0
let suppressSearchWatch = false

const totalPages = computed(() => Math.max(1, Math.ceil(totalCount.value / PAGE_SIZE)))
const selectedCount = computed(() => selectedKeys.value.size)
const isBusy = computed(() => isDeletingSelected.value || isClearingAll.value || evictingKey.value !== null)

function clearDebounce() {
  if (debounceTimer !== null) {
    clearTimeout(debounceTimer)
    debounceTimer = null
  }
}

function close() {
  if (isBusy.value) return
  emit('update:modelValue', false)
}

function formatBytes(bytes: number, decimals = 1): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B'
  const k = 1024
  const sizes = ['B', 'KB', 'MB', 'GB', 'TB']
  const i = Math.min(sizes.length - 1, Math.floor(Math.log(bytes) / Math.log(k)))
  return `${parseFloat((bytes / Math.pow(k, i)).toFixed(decimals))} ${sizes[i]}`
}

function formatTimestamp(ts: number): string {
  if (!Number.isFinite(ts) || ts <= 0) return '—'
  const ms = ts < 1e12 ? ts * 1000 : ts
  const date = new Date(ms)
  if (Number.isNaN(date.getTime())) return '—'
  return date.toLocaleDateString(undefined, {
    year: 'numeric',
    month: 'short',
    day: 'numeric',
  })
}

function entryLabel(entry: HashCacheEntry): string {
  if (entry.filePath) {
    const base = entry.filePath.split(/[/\\]/).pop()
    if (base) return base
  }
  return entry.sha1B64.length > 14 ? `${entry.sha1B64.slice(0, 14)}…` : entry.sha1B64
}

function shortSha(sha1B64: string): string {
  return sha1B64.length > 12 ? `${sha1B64.slice(0, 12)}…` : sha1B64
}

function isSelected(sha1B64: string): boolean {
  return selectedKeys.value.has(sha1B64)
}

function setEntrySelected(sha1B64: string, selected: boolean) {
  const next = new Set(selectedKeys.value)
  if (selected) {
    next.add(sha1B64)
  } else {
    next.delete(sha1B64)
  }
  selectedKeys.value = next
}

function clearSelection() {
  selectedKeys.value = new Set()
}

async function fetchEntries(targetPage = page.value) {
  if (!props.modelValue) return
  const seq = ++requestSeq
  isLoading.value = true
  loadError.value = null

  try {
    const offset = targetPage * PAGE_SIZE
    const res = await cacheApi.SearchHashEntries(
      props.accountEmail,
      searchQuery.value.trim(),
      PAGE_SIZE,
      offset,
    )
    if (seq !== requestSeq || !props.modelValue) return

    const safeTotal = Number.isFinite(res?.totalCount) ? Math.max(0, res.totalCount) : 0
    const safeEntries = Array.isArray(res?.entries) ? res.entries : []

    if (safeEntries.length === 0 && targetPage > 0 && safeTotal > 0) {
      const clampedPage = Math.max(0, Math.ceil(safeTotal / PAGE_SIZE) - 1)
      if (clampedPage !== targetPage) {
        page.value = clampedPage
        await fetchEntries(clampedPage)
        return
      }
    }

    entries.value = safeEntries
    totalCount.value = safeTotal
    page.value = targetPage
  } catch (err) {
    if (seq !== requestSeq || !props.modelValue) return
    loadError.value = err instanceof Error ? err.message : String(err)
  } finally {
    if (seq === requestSeq || !props.modelValue) {
      isLoading.value = false
    }
  }
}

function clearSearch() {
  clearDebounce()
  suppressSearchWatch = true
  searchQuery.value = ''
  selectedKeys.value = new Set()
  page.value = 0
  void nextTick().then(() => {
    suppressSearchWatch = false
  })
  void fetchEntries(0)
}

function goToPage(nextPage: number) {
  if (nextPage < 0 || nextPage >= totalPages.value || isLoading.value) return
  confirmClearAll.value = false
  void fetchEntries(nextPage)
}

async function evictEntry(entry: HashCacheEntry) {
  if (isBusy.value) return
  evictingKey.value = entry.sha1B64
  actionError.value = null
  confirmClearAll.value = false

  try {
    await cacheApi.DeleteHashEntries(props.accountEmail, [entry.sha1B64])
    const next = new Set(selectedKeys.value)
    next.delete(entry.sha1B64)
    selectedKeys.value = next
    emit('changed')
    await fetchEntries(page.value)
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err)
  } finally {
    evictingKey.value = null
  }
}

async function deleteSelected() {
  if (selectedKeys.value.size === 0 || isBusy.value) return
  isDeletingSelected.value = true
  actionError.value = null
  confirmClearAll.value = false

  const keys = Array.from(selectedKeys.value)
  try {
    await cacheApi.DeleteHashEntries(props.accountEmail, keys)
    selectedKeys.value = new Set()
    emit('changed')
    await fetchEntries(page.value)
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err)
  } finally {
    isDeletingSelected.value = false
  }
}

async function confirmAndClearAll() {
  if (isBusy.value) return
  isClearingAll.value = true
  actionError.value = null

  try {
    await cacheApi.ClearHashCache()
    requestSeq += 1
    entries.value = []
    totalCount.value = 0
    page.value = 0
    selectedKeys.value = new Set()
    confirmClearAll.value = false
    emit('changed')
  } catch (err) {
    actionError.value = err instanceof Error ? err.message : String(err)
  } finally {
    isClearingAll.value = false
  }
}

watch(
  () => [props.modelValue, props.accountEmail] as const,
  ([open]) => {
    clearDebounce()
    if (!open) {
      requestSeq += 1
      isLoading.value = false
      confirmClearAll.value = false
      return
    }

    suppressSearchWatch = true
    searchQuery.value = ''
    page.value = 0
    entries.value = []
    totalCount.value = 0
    selectedKeys.value = new Set()
    loadError.value = null
    actionError.value = null
    confirmClearAll.value = false

    void nextTick().then(() => {
      suppressSearchWatch = false
    })
    void fetchEntries(0)
  },
  { immediate: true },
)

watch(searchQuery, () => {
  if (suppressSearchWatch || !props.modelValue) return
  clearDebounce()
  confirmClearAll.value = false
  debounceTimer = setTimeout(() => {
    debounceTimer = null
    selectedKeys.value = new Set()
    void fetchEntries(0)
  }, SEARCH_DEBOUNCE_MS)
})

onUnmounted(() => {
  clearDebounce()
  requestSeq += 1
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
          aria-labelledby="cache-inspector-title"
        >
          <!-- M3E Header -->
          <div class="flex items-start justify-between gap-3 px-4 sm:px-6 pt-5 pb-4 shrink-0">
            <div class="flex items-center gap-3.5 min-w-0">
              <M3Shape
                name="puffy-diamond"
                :size="48"
                tone="tertiary"
              >
                <M3Icon
                  name="inventory_2"
                  :filled="true"
                  :size="24"
                />
              </M3Shape>
              <div class="flex flex-col min-w-0">
                <h2
                  id="cache-inspector-title"
                  class="m3-headline-small text-[var(--md-sys-color-on-surface)] truncate"
                >
                  {{ t('cacheInspector.title') }}
                </h2>
                <div class="flex flex-wrap items-center gap-2 mt-1 min-w-0">
                  <span
                    v-if="accountEmail"
                    class="m3-body-medium text-[var(--md-sys-color-on-surface-variant)] truncate max-w-full"
                    :title="accountEmail"
                  >
                    {{ accountEmail }}
                  </span>
                  <span
                    data-cache-total-badge="true"
                    class="rounded-full bg-[var(--md-sys-color-tertiary-container)] text-[var(--md-sys-color-on-tertiary-container)] px-2.5 py-0.5 m3-label-medium tabular-nums shrink-0"
                  >
                    {{ t('cacheInspector.totalBadge', { count: totalCount }) }}
                  </span>
                </div>
              </div>
            </div>

            <M3IconButton
              icon="close"
              variant="standard"
              size="s"
              :disabled="isBusy"
              :aria-label="t('cacheInspector.close')"
              class="shrink-0"
              @click="close"
            />
          </div>

          <!-- Search Toolbar -->
          <div class="px-4 sm:px-6 py-3 bg-[var(--md-sys-color-surface-container)] shrink-0 flex flex-col gap-3">
            <M3SearchBar
              id="cache-inspector-search"
              v-model="searchQuery"
              dense
              :placeholder="t('cacheInspector.searchPlaceholder')"
              :aria-label="t('cacheInspector.searchLabel')"
              :clear-label="t('cacheInspector.clearSearch')"
              @clear="clearSearch"
            />

            <!-- Contextual Selection Bar -->
            <div
              v-if="selectedCount > 0"
              data-cache-selection-bar="true"
              class="flex flex-wrap items-center justify-between gap-2 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)] px-3.5 py-2"
            >
              <div class="flex items-center gap-2">
                <M3Icon
                  name="checklist"
                  :size="20"
                />
                <span class="m3-label-large tabular-nums">
                  {{ t('cacheInspector.selectedCount', { count: selectedCount }) }}
                </span>
              </div>
              <div class="flex items-center gap-2">
                <M3Button
                  variant="text"
                  size="xs"
                  :disabled="isBusy"
                  @click="clearSelection"
                >
                  {{ t('cacheInspector.clearSelection') }}
                </M3Button>
                <M3Button
                  variant="tonal"
                  destructive
                  size="s"
                  icon="delete_sweep"
                  :loading="isDeletingSelected"
                  :disabled="isBusy && !isDeletingSelected"
                  data-cache-remove-selected="true"
                  @click="deleteSelected"
                >
                  {{ t('cacheInspector.removeSelected', { count: selectedCount }) }}
                </M3Button>
              </div>
            </div>
          </div>

          <!-- Action Error Banner -->
          <div
            v-if="actionError"
            class="mx-4 sm:mx-6 mt-3 flex items-start gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-error-container)] text-[var(--md-sys-color-on-error-container)] px-4 py-3 shrink-0"
          >
            <M3Icon
              name="error"
              :filled="true"
              :size="20"
              class="shrink-0 mt-0.5"
            />
            <span class="m3-body-medium min-w-0 break-words">
              {{ t('cacheInspector.actionError') }}: {{ actionError }}
            </span>
          </div>

          <!-- Scrollable Content Body -->
          <div class="m3-dialog-body flex-1 min-h-0 px-4 sm:px-6 py-4 overflow-y-auto">
            <!-- Loading State -->
            <div
              v-if="isLoading"
              data-cache-loading="true"
              class="flex flex-col items-center justify-center gap-3 py-12 text-[var(--md-sys-color-on-surface-variant)]"
            >
              <M3LoadingIndicator
                size="md"
                :label="t('cacheInspector.loading')"
              />
              <span class="m3-body-medium">{{ t('cacheInspector.loading') }}</span>
            </div>

            <!-- Load Error State -->
            <div
              v-else-if="loadError"
              class="flex flex-col items-center text-center gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-error-container)] text-[var(--md-sys-color-on-error-container)] p-6"
            >
              <M3Icon
                name="error"
                :filled="true"
                :size="28"
              />
              <p class="m3-body-medium break-words max-w-md">
                {{ t('cacheInspector.loadError') }}: {{ loadError }}
              </p>
              <M3Button
                variant="tonal"
                destructive
                size="s"
                icon="refresh"
                @click="fetchEntries(page)"
              >
                {{ t('cacheInspector.retry') }}
              </M3Button>
            </div>

            <!-- Empty State -->
            <div
              v-else-if="entries.length === 0"
              data-cache-empty="true"
              class="flex flex-col items-center text-center gap-3 py-10 px-4"
            >
              <M3Shape
                name="ghost-ish"
                :size="56"
                tone="secondary"
              >
                <M3Icon
                  :name="searchQuery.trim() ? 'search_off' : 'inventory_2'"
                  :filled="true"
                  :size="28"
                />
              </M3Shape>
              <div class="flex flex-col gap-1 max-w-sm">
                <h3 class="m3-title-medium text-[var(--md-sys-color-on-surface)]">
                  {{ searchQuery.trim() ? t('cacheInspector.emptySearchTitle') : t('cacheInspector.emptyTitle') }}
                </h3>
                <p class="m3-body-medium text-[var(--md-sys-color-on-surface-variant)]">
                  {{ searchQuery.trim() ? t('cacheInspector.emptySearchDesc') : t('cacheInspector.emptyDesc') }}
                </p>
              </div>
            </div>

            <!-- Paginated Segmented List -->
            <div
              v-else
              class="flex flex-col gap-1"
            >
              <div
                v-for="(entry, idx) in entries"
                :key="entry.sha1B64"
                data-cache-row="true"
                class="m3-cache-row flex items-center gap-2 px-2 py-2.5"
                :class="[
                  isSelected(entry.sha1B64)
                    ? 'bg-[var(--md-sys-color-surface-container-highest)]'
                    : 'bg-[var(--md-sys-color-surface-container)] hover:bg-[var(--md-sys-color-surface-container-highest)]',
                  entries.length === 1
                    ? 'rounded-[var(--md-sys-shape-corner-medium)]'
                    : idx === 0
                      ? 'rounded-t-[var(--md-sys-shape-corner-medium)] rounded-b-[var(--md-sys-shape-corner-extra-small)]'
                      : idx === entries.length - 1
                        ? 'rounded-t-[var(--md-sys-shape-corner-extra-small)] rounded-b-[var(--md-sys-shape-corner-medium)]'
                        : 'rounded-[var(--md-sys-shape-corner-extra-small)]',
                ]"
              >
                <M3Checkbox
                  :model-value="isSelected(entry.sha1B64)"
                  :disabled="isBusy"
                  :aria-label="t('cacheInspector.selectEntry', { name: entryLabel(entry) })"
                  data-cache-checkbox="true"
                  @update:model-value="setEntrySelected(entry.sha1B64, $event)"
                />

                <!-- Entry Details -->
                <div class="flex flex-col min-w-0 flex-1 gap-0.5">
                  <span
                    class="m3-title-medium text-[var(--md-sys-color-on-surface)] truncate"
                    :title="entryLabel(entry)"
                  >
                    {{ entryLabel(entry) }}
                  </span>
                  <span
                    class="m3-body-small text-[var(--md-sys-color-on-surface-variant)] truncate font-mono"
                    :title="entry.filePath || entry.sha1B64"
                  >
                    {{ entry.filePath || t('cacheInspector.unknownPath') }}
                  </span>
                  <div class="flex flex-wrap items-center gap-x-3 gap-y-1 mt-0.5 m3-label-small text-[var(--md-sys-color-on-surface-variant)]">
                    <span class="rounded-full bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)] px-2 py-0.5 tabular-nums">
                      {{ formatBytes(entry.fileSize) }}
                    </span>
                    <span
                      class="font-mono tabular-nums"
                      :title="entry.sha1B64"
                    >
                      SHA1: {{ shortSha(entry.sha1B64) }}
                    </span>
                    <span class="tabular-nums">
                      {{ formatTimestamp(entry.createdAt) }}
                    </span>
                  </div>
                </div>

                <!-- Individual Evict Button -->
                <div
                  v-if="evictingKey === entry.sha1B64"
                  class="flex size-12 shrink-0 items-center justify-center mr-1"
                >
                  <M3LoadingIndicator size="xs" />
                </div>
                <M3IconButton
                  v-else
                  icon="delete_outline"
                  variant="standard"
                  size="s"
                  destructive
                  :disabled="isBusy"
                  :aria-label="t('cacheInspector.evictEntry', { name: entryLabel(entry) })"
                  :title="t('cacheInspector.evict')"
                  data-cache-evict="true"
                  class="shrink-0 mr-1"
                  @click="evictEntry(entry)"
                />
              </div>
            </div>
          </div>

          <!-- Inline Two-Step Clear All Confirmation Strip -->
          <div
            v-if="confirmClearAll"
            data-cache-clear-confirm="true"
            class="mx-4 sm:mx-6 mb-3 flex flex-wrap items-center justify-between gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-error-container)] text-[var(--md-sys-color-on-error-container)] px-4 py-3 shrink-0"
          >
            <div class="flex items-center gap-2.5 min-w-0 flex-1">
              <M3Icon
                name="warning"
                :filled="true"
                :size="20"
                class="shrink-0"
              />
              <span class="m3-body-medium">
                {{ t('cacheInspector.clearAllConfirmPrompt') }}
              </span>
            </div>
            <div class="flex items-center gap-2 shrink-0">
              <M3Button
                variant="text"
                size="s"
                :disabled="isClearingAll"
                @click="confirmClearAll = false"
              >
                {{ t('cacheInspector.cancel') }}
              </M3Button>
              <M3Button
                variant="filled"
                destructive
                size="s"
                icon="delete_forever"
                :loading="isClearingAll"
                data-cache-confirm-clear-btn="true"
                @click="confirmAndClearAll"
              >
                {{ t('cacheInspector.confirmClearAll') }}
              </M3Button>
            </div>
          </div>

          <!-- Footer: Pagination + Clear All + Close -->
          <div class="px-4 sm:px-6 py-4 bg-[var(--md-sys-color-surface-container)] flex flex-wrap items-center justify-between gap-3 shrink-0">
            <M3ButtonGroup>
              <M3Button
                variant="outlined"
                size="s"
                icon="chevron_left"
                :disabled="page <= 0 || isLoading || isBusy"
                data-cache-prev="true"
                @click="goToPage(page - 1)"
              >
                {{ t('cacheInspector.previousPage') }}
              </M3Button>
              <span
                data-cache-page-indicator="true"
                class="px-1 m3-label-medium text-[var(--md-sys-color-on-surface-variant)] tabular-nums whitespace-nowrap"
              >
                {{ t('cacheInspector.pageIndicator', { page: page + 1, totalPages }) }}
              </span>
              <M3Button
                variant="outlined"
                size="s"
                trailing-icon="chevron_right"
                :disabled="page >= totalPages - 1 || isLoading || isBusy"
                data-cache-next="true"
                @click="goToPage(page + 1)"
              >
                {{ t('cacheInspector.nextPage') }}
              </M3Button>
            </M3ButtonGroup>

            <M3ButtonGroup class="flex-wrap ml-auto">
              <M3Button
                v-if="!confirmClearAll"
                variant="outlined"
                destructive
                size="s"
                icon="delete_forever"
                :disabled="totalCount === 0 || isLoading || isBusy"
                data-cache-clear-all-btn="true"
                @click="confirmClearAll = true"
              >
                {{ t('cacheInspector.clearAll') }}
              </M3Button>
              <M3Button
                variant="filled"
                size="s"
                :disabled="isBusy"
                @click="close"
              >
                {{ t('cacheInspector.close') }}
              </M3Button>
            </M3ButtonGroup>
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.m3-cache-row {
  transition: background-color var(--md-sys-motion-effects-fast);
}
</style>
