<script setup lang="ts">
import { computed, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Clipboard } from '@wailsio/runtime'
import { toast } from 'vue-sonner'
import { ConfigManager } from '../../bindings/app/core'
import type { DiagnosticStatus, DiagnosticsReport } from '../types/diagnostics'
import { useDialogFocusTrap } from '../utils/useDialogFocusTrap'
import M3Button from './ui/M3Button.vue'
import M3ButtonGroup from './ui/M3ButtonGroup.vue'
import M3Icon from './ui/M3Icon.vue'
import M3IconButton from './ui/M3IconButton.vue'
import M3LoadingIndicator from './ui/M3LoadingIndicator.vue'
import M3Shape from './ui/M3Shape.vue'

interface DiagnosticsBindings {
  RunDiagnostics: () => Promise<DiagnosticsReport>
  FormatDiagnosticsReport: (report: DiagnosticsReport) => Promise<string>
}

const props = withDefaults(
  defineProps<{
    modelValue: boolean
    autoRun?: boolean
  }>(),
  {
    autoRun: true,
  },
)

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void
}>()

const { t } = useI18n()

const dialogCardRef = ref<HTMLElement | null>(null)
useDialogFocusTrap(() => props.modelValue, dialogCardRef, {
  onEscape: close,
})

const isRunning = ref(false)
const isCopying = ref(false)
const copied = ref(false)
const runError = ref('')
const report = ref<DiagnosticsReport | null>(null)

let runSequence = 0
let copyResetTimer: ReturnType<typeof setTimeout> | null = null

const osVersionLabel = computed(() => {
  if (!report.value) return ''
  const parts: string[] = []
  if (report.value.appVersion) {
    parts.push(`v${report.value.appVersion.replace(/^v/i, '')}`)
  }
  const platform = [report.value.os, report.value.arch].filter(Boolean).join('/')
  if (platform) {
    parts.push(platform)
  }
  return parts.join(' • ')
})

function statusIcon(status: DiagnosticStatus): string {
  switch (status) {
    case 'passed':
      return 'check_circle'
    case 'warning':
      return 'warning'
    case 'failed':
      return 'error'
    case 'not_applicable':
    default:
      return 'remove_circle_outline'
  }
}

function statusBadgeClasses(status: DiagnosticStatus): string {
  switch (status) {
    case 'passed':
      return 'bg-[var(--md-sys-color-success-container)] text-[var(--md-sys-color-on-success-container)]'
    case 'warning':
      return 'bg-[var(--md-sys-color-warning-container)] text-[var(--md-sys-color-on-warning-container)]'
    case 'failed':
      return 'bg-[var(--md-sys-color-error-container)] text-[var(--md-sys-color-on-error-container)]'
    case 'not_applicable':
    default:
      return 'bg-[var(--md-sys-color-surface-container-highest)] text-[var(--md-sys-color-on-surface-variant)]'
  }
}

function rowCornerClasses(idx: number, total: number): string {
  if (total <= 1) {
    return 'rounded-[var(--md-sys-shape-corner-medium)]'
  }
  if (idx === 0) {
    return 'rounded-t-[var(--md-sys-shape-corner-medium)] rounded-b-[var(--md-sys-shape-corner-extra-small)]'
  }
  if (idx === total - 1) {
    return 'rounded-t-[var(--md-sys-shape-corner-extra-small)] rounded-b-[var(--md-sys-shape-corner-medium)]'
  }
  return 'rounded-[var(--md-sys-shape-corner-extra-small)]'
}

async function runDiagnostics() {
  if (isRunning.value) return

  const seq = ++runSequence
  isRunning.value = true
  runError.value = ''

  try {
    const api = ConfigManager as unknown as DiagnosticsBindings
    const result = await api.RunDiagnostics()
    if (!props.modelValue || seq !== runSequence) return
    report.value = result
  } catch (err: unknown) {
    if (!props.modelValue || seq !== runSequence) return
    runError.value = err instanceof Error ? err.message : String(err)
  } finally {
    if (seq === runSequence) {
      isRunning.value = false
    }
  }
}

async function copyRedactedReport() {
  if (!report.value || isRunning.value || isCopying.value) return

  isCopying.value = true
  try {
    const api = ConfigManager as unknown as DiagnosticsBindings
    const formatted = await api.FormatDiagnosticsReport(report.value)

    try {
      await Clipboard.SetText(formatted)
    } catch {
      if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(formatted)
      } else {
        throw new Error('Clipboard unavailable')
      }
    }

    copied.value = true
    toast.success(t('diagnostics.copySuccess'))
    if (copyResetTimer) {
      clearTimeout(copyResetTimer)
    }
    copyResetTimer = setTimeout(() => {
      copied.value = false
      copyResetTimer = null
    }, 1500)
  } catch (err: unknown) {
    toast.error(t('diagnostics.copyFailed'), {
      description: err instanceof Error ? err.message : String(err),
    })
  } finally {
    isCopying.value = false
  }
}

function close() {
  emit('update:modelValue', false)
}

watch(
  () => props.modelValue,
  (open) => {
    if (open && props.autoRun && !report.value && !isRunning.value) {
      void runDiagnostics()
    }
  },
  { immediate: true },
)

onUnmounted(() => {
  runSequence++
  if (copyResetTimer) {
    clearTimeout(copyResetTimer)
    copyResetTimer = null
  }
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
          class="m3-dialog-card m3-dialog-capped m3-dialog-fullscreen-compact max-sm:h-[100dvh] max-sm:max-h-[100dvh] max-sm:max-w-none max-sm:rounded-none relative flex flex-col w-full max-w-2xl rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container-high)] overflow-hidden select-none outline-none focus-visible:outline-[3px] focus-visible:outline-[var(--md-sys-color-primary)]"
          role="dialog"
          aria-modal="true"
          aria-labelledby="diagnostics-modal-title"
          style="--wails-draggable: none"
        >
          <!-- M3E Header -->
          <div class="flex items-start justify-between gap-3 px-6 pt-6 pb-4 shrink-0">
            <div class="flex items-center gap-3.5 min-w-0">
              <M3Shape
                name="gem"
                :size="48"
                tone="tertiary"
              >
                <M3Icon
                  name="monitor_heart"
                  :filled="true"
                  :size="24"
                />
              </M3Shape>
              <div class="flex flex-col min-w-0">
                <h2
                  id="diagnostics-modal-title"
                  class="m3-headline-small text-[var(--md-sys-color-on-surface)]"
                >
                  {{ t('diagnostics.title') }}
                </h2>
                <p class="m3-body-medium text-[var(--md-sys-color-on-surface-variant)] mt-0.5">
                  {{ t('diagnostics.subtitle') }}
                </p>
              </div>
            </div>

            <M3IconButton
              icon="close"
              variant="standard"
              size="s"
              :aria-label="t('diagnostics.closeAria')"
              class="shrink-0"
              data-testid="diagnostics-close-icon-btn"
              @click="close"
            />
          </div>

          <!-- Scrollable Body -->
          <div class="m3-dialog-body flex-1 min-h-0 px-6 py-2 overflow-y-auto flex flex-col gap-4">
            <!-- Summary Pill Row -->
            <div
              v-if="report && !isRunning"
              class="flex flex-wrap items-center gap-2"
              data-testid="diagnostics-summary-row"
            >
              <span
                class="inline-flex items-center gap-1.5 rounded-full bg-[var(--md-sys-color-success-container)] text-[var(--md-sys-color-on-success-container)] px-3 py-1 m3-label-medium"
                data-testid="diagnostics-summary-passed"
              >
                <M3Icon
                  name="check_circle"
                  :filled="true"
                  :size="16"
                />
                <span>{{ t('diagnostics.summaryPassed', { count: report.passedCount }) }}</span>
              </span>

              <span
                class="inline-flex items-center gap-1.5 rounded-full bg-[var(--md-sys-color-warning-container)] text-[var(--md-sys-color-on-warning-container)] px-3 py-1 m3-label-medium"
                data-testid="diagnostics-summary-warning"
              >
                <M3Icon
                  name="warning"
                  :filled="true"
                  :size="16"
                />
                <span>{{ t('diagnostics.summaryWarning', { count: report.warningCount }) }}</span>
              </span>

              <span
                class="inline-flex items-center gap-1.5 rounded-full bg-[var(--md-sys-color-error-container)] text-[var(--md-sys-color-on-error-container)] px-3 py-1 m3-label-medium"
                data-testid="diagnostics-summary-failed"
              >
                <M3Icon
                  name="error"
                  :filled="true"
                  :size="16"
                />
                <span>{{ t('diagnostics.summaryFailed', { count: report.failedCount }) }}</span>
              </span>

              <span
                v-if="osVersionLabel"
                class="inline-flex items-center gap-1.5 rounded-full bg-[var(--md-sys-color-tertiary-container)] text-[var(--md-sys-color-on-tertiary-container)] px-3 py-1 m3-label-medium"
                data-testid="diagnostics-summary-env"
              >
                <M3Icon
                  name="devices"
                  :size="16"
                />
                <span>{{ osVersionLabel }}</span>
              </span>
            </div>

            <!-- Running State -->
            <div
              v-if="isRunning"
              class="flex flex-col items-center justify-center gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] p-8 text-center"
              data-testid="diagnostics-running"
            >
              <M3LoadingIndicator
                size="md"
                :label="t('diagnostics.running')"
              />
              <span class="m3-title-medium text-[var(--md-sys-color-on-surface)]">
                {{ t('diagnostics.running') }}
              </span>
              <span class="m3-body-medium text-[var(--md-sys-color-on-surface-variant)]">
                {{ t('diagnostics.runningDesc') }}
              </span>
            </div>

            <!-- Error State -->
            <div
              v-else-if="runError"
              class="flex items-start gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-error-container)] text-[var(--md-sys-color-on-error-container)] p-4"
              role="alert"
              data-testid="diagnostics-error"
            >
              <M3Icon
                name="error"
                :filled="true"
                :size="20"
                class="shrink-0 mt-0.5"
              />
              <div class="flex flex-col gap-0.5 min-w-0">
                <span class="m3-title-medium !text-[var(--md-sys-color-on-error-container)]">
                  {{ t('diagnostics.errorTitle') }}
                </span>
                <span class="m3-body-medium !text-[var(--md-sys-color-on-error-container)] leading-relaxed break-words">
                  {{ runError }}
                </span>
              </div>
            </div>

            <!-- Segmented M3E Checks List -->
            <div
              v-else-if="report"
              class="flex flex-col gap-1"
              role="list"
              data-testid="diagnostics-check-list"
            >
              <div
                v-if="report.checks.length === 0"
                class="rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] p-6 text-center m3-body-medium text-[var(--md-sys-color-on-surface-variant)]"
              >
                {{ t('diagnostics.noChecks') }}
              </div>

              <div
                v-for="(check, idx) in report.checks"
                :key="check.id || idx"
                role="listitem"
                class="flex items-start gap-3.5 bg-[var(--md-sys-color-surface-container)] p-4"
                :class="rowCornerClasses(idx, report.checks.length)"
                :data-testid="`diagnostic-check-${check.id}`"
              >
                <div
                  class="flex size-10 shrink-0 items-center justify-center rounded-[var(--md-sys-shape-corner-small)]"
                  :class="statusBadgeClasses(check.status)"
                  :data-status="check.status"
                >
                  <M3Icon
                    :name="statusIcon(check.status)"
                    :filled="check.status !== 'not_applicable'"
                    :size="20"
                  />
                </div>

                <div class="flex flex-1 min-w-0 flex-col gap-1">
                  <div class="flex flex-wrap items-center justify-between gap-2">
                    <span class="m3-title-small text-[var(--md-sys-color-on-surface)]">
                      {{ check.name }}
                    </span>
                    <span
                      v-if="check.durationMs > 0"
                      class="rounded-full bg-[var(--md-sys-color-surface-container-highest)] px-2.5 py-0.5 m3-label-small text-[var(--md-sys-color-on-surface-variant)] tabular-nums shrink-0"
                      data-testid="diagnostic-latency"
                    >
                      {{ check.durationMs }} ms
                    </span>
                  </div>

                  <p class="m3-body-small text-[var(--md-sys-color-on-surface-variant)] leading-relaxed">
                    {{ check.description }}
                  </p>

                  <p
                    v-if="check.details"
                    class="m3-body-small font-mono text-[var(--md-sys-color-on-surface)] bg-[var(--md-sys-color-surface-container-low)] rounded-[var(--md-sys-shape-corner-small)] px-3 py-2 mt-1 break-words"
                  >
                    {{ check.details }}
                  </p>
                </div>
              </div>
            </div>

            <!-- Idle / Not Yet Run State -->
            <div
              v-else
              class="flex flex-col items-center justify-center gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] p-6 text-center"
              data-testid="diagnostics-idle"
            >
              <M3Shape
                name="4-leaf-clover"
                :size="48"
                tone="secondary"
              >
                <M3Icon
                  name="troubleshoot"
                  :size="24"
                />
              </M3Shape>
              <p class="m3-body-medium text-[var(--md-sys-color-on-surface-variant)]">
                {{ t('diagnostics.notRunYet') }}
              </p>
            </div>

            <!-- Privacy Note -->
            <div class="flex items-start gap-2.5 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container-low)] px-4 py-3 text-[var(--md-sys-color-on-surface-variant)]">
              <M3Icon
                name="verified_user"
                :size="18"
                class="shrink-0 mt-0.5 text-[var(--md-sys-color-tertiary)]"
              />
              <p class="m3-body-small leading-relaxed">
                {{ t('diagnostics.privacyNote') }}
              </p>
            </div>
          </div>

          <!-- Footer -->
          <div class="px-6 py-4 bg-[var(--md-sys-color-surface-container)] flex flex-wrap items-center justify-between gap-3 shrink-0">
            <M3Button
              variant="text"
              size="s"
              data-testid="diagnostics-close-btn"
              @click="close"
            >
              <span>{{ t('diagnostics.close') }}</span>
            </M3Button>

            <M3ButtonGroup class="flex-wrap justify-end">
              <M3Button
                variant="tonal"
                size="s"
                :icon="copied ? 'check' : 'content_copy'"
                :disabled="!report || isRunning || isCopying"
                data-testid="diagnostics-copy-btn"
                @click="copyRedactedReport"
              >
                <span>{{ copied ? t('diagnostics.copied') : t('diagnostics.copyReport') }}</span>
              </M3Button>

              <M3Button
                variant="filled"
                size="m"
                icon="play_arrow"
                :loading="isRunning"
                :disabled="isRunning"
                data-testid="diagnostics-run-btn"
                @click="runDiagnostics"
              >
                <span>{{ t('diagnostics.run') }}</span>
              </M3Button>
            </M3ButtonGroup>
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.m3-title-small {
  font-family: var(--m3-font-sans);
  font-size: var(--md-sys-typescale-title-small-size);
  line-height: var(--md-sys-typescale-title-small-line-height);
  font-weight: var(--md-sys-typescale-title-small-emphasized-weight, var(--md-sys-typescale-title-small-weight));
  letter-spacing: var(--md-sys-typescale-title-small-tracking);
  font-variation-settings: 'ROND' 100;
  font-optical-sizing: auto;
}
</style>
