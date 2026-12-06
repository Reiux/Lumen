<script setup lang="ts">
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import M3Button from './ui/M3Button.vue'
import M3ButtonGroup from './ui/M3ButtonGroup.vue'
import M3Icon from './ui/M3Icon.vue'
import M3IconButton from './ui/M3IconButton.vue'
import M3Shape from './ui/M3Shape.vue'
import M3Switch from './ui/M3Switch.vue'
import M3LoadingIndicator from './ui/M3LoadingIndicator.vue'
import { useDialogFocusTrap } from '../utils/useDialogFocusTrap'

const { t } = useI18n()

export interface ReviewItem {
  name: string
  path: string
  sizeBytes: number
}

export interface ReviewSummary {
  items: ReviewItem[]
  totalCount: number
  totalBytes: number
  hasFolder?: boolean
}

const props = defineProps<{
  open: boolean
  summary: ReviewSummary | null
  includeSubfolders?: boolean
  isRescanning?: boolean
}>()

const emit = defineEmits<{
  (e: 'cancel'): void
  (e: 'confirm'): void
  (e: 'update:includeSubfolders', value: boolean): void
}>()

const dialogCardRef = ref<HTMLElement | null>(null)
useDialogFocusTrap(() => Boolean(props.open && props.summary), dialogCardRef, {
  onEscape: () => emit('cancel'),
})

function formatBytes(bytes: number, decimals = 1): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B'
  const k = 1024
  const sizes = ['B', 'KB', 'MB', 'GB', 'TB']
  const i = Math.min(sizes.length - 1, Math.floor(Math.log(bytes) / Math.log(k)))
  return `${parseFloat((bytes / Math.pow(k, i)).toFixed(decimals))} ${sizes[i]}`
}
</script>

<template>
  <Teleport to="body">
    <Transition name="m3-dialog-modal">
      <div
        v-if="open && summary"
        class="m3-dialog-wrapper fixed inset-0 z-50 grid place-items-center p-4 max-sm:p-0 select-none overflow-y-auto"
        @click.self="emit('cancel')"
      >
        <div
          ref="dialogCardRef"
          tabindex="-1"
          class="m3-dialog-card m3-dialog-capped m3-dialog-fullscreen-compact max-sm:h-[100dvh] max-sm:max-h-[100dvh] max-sm:max-w-none max-sm:rounded-none relative flex flex-col w-full max-w-lg max-h-[85vh] rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container-high)] overflow-hidden outline-none focus-visible:outline-[3px] focus-visible:outline-[var(--md-sys-color-primary)]"
          role="dialog"
          aria-modal="true"
          aria-labelledby="review-confirm-title"
          aria-describedby="review-confirm-desc"
        >
          <!-- M3E Header -->
          <div class="flex items-start justify-between gap-3 px-6 pt-6 pb-4 shrink-0">
            <div class="flex items-center gap-3.5 min-w-0">
              <M3Shape
                name="flower"
                :size="48"
                tone="tertiary"
              >
                <M3Icon
                  name="cloud_upload"
                  :filled="true"
                  :size="24"
                />
              </M3Shape>
              <div class="flex flex-col min-w-0">
                <h3
                  id="review-confirm-title"
                  class="m3-headline-small text-[var(--md-sys-color-on-surface)]"
                >
                  {{ t('dialogs.review.title') }}
                </h3>
                <div class="flex flex-wrap items-center gap-2 mt-1">
                  <span class="rounded-full bg-[var(--md-sys-color-tertiary-container)] text-[var(--md-sys-color-on-tertiary-container)] px-2.5 py-0.5 m3-label-medium tabular-nums">
                    {{ t('dialogs.review.found', { count: summary.totalCount, bytes: formatBytes(summary.totalBytes) }) }}
                  </span>
                </div>
              </div>
            </div>

            <M3IconButton
              icon="close"
              variant="standard"
              size="s"
              :aria-label="t('dialogs.review.cancel')"
              class="shrink-0"
              @click="emit('cancel')"
            />
          </div>

          <!-- Scrollable Body -->
          <div class="m3-dialog-body flex-1 min-h-0 px-6 py-2 overflow-y-auto flex flex-col gap-4">
            <!-- Description -->
            <p
              id="review-confirm-desc"
              class="m3-body-medium leading-relaxed text-[var(--md-sys-color-on-surface-variant)]"
            >
              {{ t('dialogs.review.description') }}
            </p>

            <!-- Include Subfolders Toggle (nested corner: outer 28 - p-6 24 = 4..12px -> medium 12px) -->
            <div
              v-if="summary.hasFolder"
              class="flex items-center justify-between gap-4 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] px-4 py-3.5 shrink-0"
            >
              <div class="flex flex-col pr-2">
                <span class="m3-title-medium text-[var(--md-sys-color-on-surface)]">
                  {{ t('dialogs.review.includeSubfolders') }}
                </span>
                <span class="m3-body-medium mt-0.5 text-[var(--md-sys-color-on-surface-variant)]">
                  {{ t('dialogs.review.includeSubfoldersSubtitle') }}
                </span>
              </div>
              <div class="flex items-center gap-2 shrink-0">
                <M3LoadingIndicator
                  v-if="isRescanning"
                  size="xs"
                  class="text-[var(--md-sys-color-primary)]"
                />
                <M3Switch
                  :model-value="includeSubfolders"
                  :disabled="isRescanning"
                  :aria-label="t('dialogs.review.includeSubfolders')"
                  @update:model-value="emit('update:includeSubfolders', $event)"
                />
              </div>
            </div>

            <!-- M3E Grouped Segmented File List (4px gaps, 12px outer / 4px inner corners) -->
            <div class="flex flex-col gap-1 pb-2">
              <div
                v-for="(item, idx) in summary.items"
                :key="idx"
                class="m3-review-row flex items-center justify-between px-4 py-3 gap-3 bg-[var(--md-sys-color-surface-container)] hover:bg-[var(--md-sys-color-surface-container-highest)]"
                :class="[
                  summary.items.length === 1
                    ? 'rounded-[var(--md-sys-shape-corner-medium)]'
                    : idx === 0
                      ? 'rounded-t-[var(--md-sys-shape-corner-medium)] rounded-b-[var(--md-sys-shape-corner-extra-small)]'
                      : idx === summary.items.length - 1
                        ? 'rounded-t-[var(--md-sys-shape-corner-extra-small)] rounded-b-[var(--md-sys-shape-corner-medium)]'
                        : 'rounded-[var(--md-sys-shape-corner-extra-small)]',
                ]"
              >
                <div class="flex flex-col min-w-0 pr-2">
                  <span class="m3-label-large text-[var(--md-sys-color-on-surface)] truncate font-mono">
                    {{ item.name || item.path.split(/[/\\]/).pop() || t('upload.unknownFile') }}
                  </span>
                  <span class="m3-body-small text-[var(--md-sys-color-on-surface-variant)] truncate">
                    {{ item.path }}
                  </span>
                </div>
                <span class="rounded-full bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)] px-2.5 py-0.5 m3-label-medium tabular-nums shrink-0">
                  {{ formatBytes(item.sizeBytes) }}
                </span>
              </div>
            </div>
          </div>

          <!-- M3E Footer Chrome -->
          <div class="px-6 py-4 bg-[var(--md-sys-color-surface-container)] flex flex-wrap items-center justify-end gap-2 shrink-0">
            <M3ButtonGroup class="flex-wrap justify-end">
              <M3Button
                variant="text"
                size="s"
                @click="emit('cancel')"
              >
                {{ t('dialogs.review.cancel') }}
              </M3Button>
              <M3Button
                variant="filled"
                size="m"
                icon="cloud_upload"
                :disabled="isRescanning || summary.totalCount === 0"
                @click="emit('confirm')"
              >
                {{ t('dialogs.review.startBackup') }} ({{ summary.totalCount }})
              </M3Button>
            </M3ButtonGroup>
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.m3-review-row {
  transition: background-color var(--md-sys-motion-effects-fast);
}
</style>
