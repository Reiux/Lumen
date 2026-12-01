<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Browser } from '@wailsio/runtime'
import { ConfigManager } from '../../bindings/app/core'
import { hasTauri } from '../tauri-compat/wails-runtime'
import { isSafeHttpUrl } from '../utils/markdown'
import M3Button from './ui/M3Button.vue'
import M3ButtonGroup from './ui/M3ButtonGroup.vue'
import M3Icon from './ui/M3Icon.vue'
import M3IconButton from './ui/M3IconButton.vue'
import M3LoadingIndicator from './ui/M3LoadingIndicator.vue'
import M3Markdown from './ui/M3Markdown.vue'
import M3Shape from './ui/M3Shape.vue'
import { useDialogFocusTrap } from '../utils/useDialogFocusTrap'

const RELEASES_URL = 'https://github.com/Reiux/Lumen/releases'

const { t } = useI18n()

const props = defineProps<{
  modelValue: boolean
  version: string
}>()

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void
}>()

const dialogCardRef = ref<HTMLElement | null>(null)
useDialogFocusTrap(() => props.modelValue, dialogCardRef, {
  onEscape: close,
})

const isLoading = ref(false)
const fetchedNotes = ref('')
const lastFetchedVersion = ref('')

const normalizedVersion = computed(() => (props.version || '').replace(/^v/i, ''))

const displayNotes = computed(() => {
  if (fetchedNotes.value && fetchedNotes.value.trim()) {
    return fetchedNotes.value
  }
  return t('whatsNew.fallbackNotes', { version: normalizedVersion.value || '2.2.0' })
})

watch(
  () => [props.modelValue, props.version] as const,
  async ([open, ver]) => {
    if (!open || !ver) return
    if (ver === lastFetchedVersion.value && fetchedNotes.value) return

    isLoading.value = true
    const tag = ver.startsWith('v') ? ver : `v${ver}`
    try {
      const notes = await ConfigManager.GetReleaseNotes(tag)
      if (!props.modelValue || props.version !== ver) return
      fetchedNotes.value = notes || ''
      lastFetchedVersion.value = ver
    } catch {
      if (!props.modelValue || props.version !== ver) return
      fetchedNotes.value = ''
    } finally {
      if (props.version === ver || !props.modelValue) {
        isLoading.value = false
      }
    }
  },
  { immediate: true },
)

function close() {
  emit('update:modelValue', false)
}

function openReleasesPage() {
  if (!isSafeHttpUrl(RELEASES_URL)) return
  Browser.OpenURL(RELEASES_URL).catch(() => {
    if (!hasTauri()) {
      window.open(RELEASES_URL, '_blank', 'noopener,noreferrer')
    }
  })
}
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
          class="m3-dialog-card m3-dialog-capped m3-dialog-fullscreen-compact max-sm:h-[100dvh] max-sm:max-h-[100dvh] max-sm:max-w-none max-sm:rounded-none relative flex flex-col w-full max-w-xl rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container-high)] overflow-hidden select-none outline-none focus-visible:outline-[3px] focus-visible:outline-[var(--md-sys-color-primary)]"
          role="dialog"
          aria-modal="true"
          aria-labelledby="whats-new-modal-title"
        >
          <!-- M3E Header -->
          <div class="flex items-start justify-between gap-3 px-6 pt-6 pb-4 shrink-0">
            <div class="flex items-center gap-3.5 min-w-0">
              <M3Shape
                name="12-sided-cookie"
                :size="48"
                tone="tertiary"
              >
                <M3Icon
                  name="auto_awesome"
                  :filled="true"
                  :size="24"
                />
              </M3Shape>
              <div class="flex flex-col min-w-0">
                <h2
                  id="whats-new-modal-title"
                  class="m3-headline-small text-[var(--md-sys-color-on-surface)]"
                >
                  {{ t('whatsNew.title') }}
                </h2>
                <div class="flex items-center gap-2 mt-1">
                  <span class="rounded-full bg-[var(--md-sys-color-tertiary-container)] text-[var(--md-sys-color-on-tertiary-container)] px-2.5 py-0.5 m3-label-medium">
                    v{{ normalizedVersion }}
                  </span>
                </div>
              </div>
            </div>

            <M3IconButton
              icon="close"
              variant="standard"
              size="s"
              :aria-label="t('whatsNew.close')"
              class="shrink-0"
              @click="close"
            />
          </div>

          <!-- Body -->
          <div class="m3-dialog-body flex-1 min-h-0 px-6 py-2 overflow-y-auto">
            <div class="rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] p-5">
              <div
                v-if="isLoading"
                class="flex items-center justify-center gap-3 py-8 text-[var(--md-sys-color-on-surface-variant)]"
              >
                <M3LoadingIndicator size="xs" />
                <span class="m3-body-medium">{{ t('whatsNew.loading') }}</span>
              </div>
              <M3Markdown
                v-else
                :content="displayNotes"
              />
            </div>
          </div>

          <!-- Footer -->
          <div class="px-6 py-4 bg-[var(--md-sys-color-surface-container)] flex flex-wrap items-center justify-end gap-2 shrink-0">
            <M3ButtonGroup class="flex-wrap justify-end">
              <M3Button
                variant="text"
                size="s"
                icon="open_in_new"
                @click="openReleasesPage"
              >
                {{ t('whatsNew.viewAllReleases') }}
              </M3Button>
              <M3Button
                variant="filled"
                size="s"
                @click="close"
              >
                {{ t('whatsNew.gotIt') }}
              </M3Button>
            </M3ButtonGroup>
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>
