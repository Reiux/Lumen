<script setup lang="ts">
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import type { ThreadStatus } from '../utils/UploadManager'
import { formatThreadMessage } from '../utils/statusTranslation'

const { t } = useI18n()

const props = defineProps<{
  thread: ThreadStatus
}>()

const statusConfig = computed(() => {
  switch (props.thread.Status) {
    case 'error':
      return {
        color: 'text-[var(--md-sys-color-on-error-container)]',
        bg: 'bg-[var(--md-sys-color-error-container)]',
        label: t('thread.error'),
      }
    case 'completed':
      return {
        color: 'text-[var(--md-sys-color-on-tertiary-container)]',
        bg: 'bg-[var(--md-sys-color-tertiary-container)]',
        label: t('thread.done'),
      }
    case 'skipped':
      return {
        color: 'text-[var(--md-sys-color-on-surface-variant)]',
        bg: 'bg-[var(--md-sys-color-surface-container-highest)]',
        label: t('thread.skipped'),
      }
    case 'uploading':
      if (props.thread.Attempt > 1) {
        return {
          color: 'text-[var(--md-sys-color-on-secondary-container)]',
          bg: 'bg-[var(--md-sys-color-secondary-container)]',
          label: t('thread.retry', { attempt: props.thread.Attempt - 1 }),
        }
      }
      return {
        color: 'text-[var(--md-sys-color-on-primary-container)]',
        bg: 'bg-[var(--md-sys-color-primary-container)]',
        label: t('thread.backingUp'),
      }
    case 'hashing':
      return {
        color: 'text-[var(--md-sys-color-on-secondary-container)]',
        bg: 'bg-[var(--md-sys-color-secondary-container)]',
        label: t('thread.hashing'),
      }
    case 'checking':
      return {
        color: 'text-[var(--md-sys-color-on-surface-variant)]',
        bg: 'bg-[var(--md-sys-color-surface-container-high)]',
        label: t('thread.checking'),
      }
    case 'finalizing':
      return {
        color: 'text-[var(--md-sys-color-on-tertiary-container)]',
        bg: 'bg-[var(--md-sys-color-tertiary-container)]',
        label: t('thread.finalizing'),
      }
    default:
      return {
        color: 'text-[var(--md-sys-color-on-surface-variant)]',
        bg: 'bg-[var(--md-sys-color-surface-container-high)]',
        label: props.thread.Status,
      }
  }
})

const uploadPercent = computed(() => {
  if (props.thread.Status !== 'uploading' || !props.thread.BytesTotal) {
    return null
  }
  return Math.round((props.thread.BytesUploaded / props.thread.BytesTotal) * 100)
})

function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return '0 B'
  const k = 1024
  const sizes = ['B', 'KB', 'MB', 'GB', 'TB']
  const i = Math.min(sizes.length - 1, Math.floor(Math.log(bytes) / Math.log(k)))
  return parseFloat((bytes / Math.pow(k, i)).toFixed(1)) + ' ' + sizes[i]
}

const fileSizeDisplay = computed(() => {
  if (props.thread.Status !== 'uploading' || !props.thread.BytesTotal) {
    return null
  }
  return `${formatBytes(props.thread.BytesUploaded)} / ${formatBytes(props.thread.BytesTotal)}`
})

const statusMessage = computed(() => formatThreadMessage((props.thread.Message || '').replace(/^Error:\s*/, ''), t))
</script>

<template>
  <div class="m3-thread-progress-card flex flex-col gap-2 rounded-[var(--md-sys-shape-corner-large-increased)] bg-[var(--md-sys-color-surface-container)] p-3.5 select-none">
    <div class="flex items-center justify-between gap-2">
      <span class="rounded-full bg-[var(--md-sys-color-surface-container-high)] px-2 py-0.5 m3-label-small text-[var(--md-sys-color-on-surface-variant)]">
        {{ t('thread.worker', { id: thread.WorkerID }) }}
      </span>
      <span
        class="inline-flex items-center rounded-full px-2.5 py-0.5 m3-label-small"
        :class="[statusConfig.bg, statusConfig.color]"
      >
        {{ statusConfig.label }}
      </span>
    </div>

    <div class="flex flex-col gap-0.5 min-w-0">
      <span
        class="truncate m3-title-medium text-[var(--md-sys-color-on-surface)]"
        :title="thread.FileName || thread.FilePath"
      >
        {{ thread.FileName || t('thread.processing') }}
      </span>
      <span
        v-if="statusMessage"
        class="truncate m3-body-medium text-[var(--md-sys-color-on-surface-variant)]"
      >
        {{ statusMessage }}
      </span>
    </div>

    <!-- Mini Progress for thread -->
    <div
      v-if="uploadPercent !== null"
      class="flex flex-col gap-1 pt-0.5"
    >
      <div class="relative h-1.5 w-full overflow-hidden rounded-full bg-[var(--md-sys-color-surface-container-highest)]">
        <div
          class="m3-thread-progress-fill h-full rounded-full bg-[var(--md-sys-color-primary)]"
          :style="{ width: `${uploadPercent}%` }"
        />
      </div>
      <div class="flex items-center justify-between m3-body-medium text-[var(--md-sys-color-on-surface-variant)]">
        <span>{{ fileSizeDisplay }}</span>
        <span class="tabular-nums">{{ uploadPercent }}%</span>
      </div>
    </div>
  </div>
</template>

<style scoped>
.m3-thread-progress-card {
  transition: background-color var(--md-sys-motion-effects-fast),
              color var(--md-sys-motion-effects-fast);
}

.m3-thread-progress-fill {
  transition: width var(--md-sys-motion-spatial);
}
</style>
