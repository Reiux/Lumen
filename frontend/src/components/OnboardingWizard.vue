<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useDialogFocusTrap } from '../utils/useDialogFocusTrap'
import LumenLogo from './LumenLogo.vue'
import M3Button from './ui/M3Button.vue'
import M3ButtonGroup from './ui/M3ButtonGroup.vue'
import M3Icon from './ui/M3Icon.vue'
import M3IconButton from './ui/M3IconButton.vue'
import M3Shape from './ui/M3Shape.vue'
import M3Switch from './ui/M3Switch.vue'
import M3WavyProgress from './ui/M3WavyProgress.vue'

type WizardStep = 1 | 2 | 3 | 4
type QualityMode = 'original' | 'saver' | 'quota'

const props = defineProps<{
  modelValue: boolean
  accounts: string[]
  watchedFolders: string[]
  saver: boolean
  useQuota: boolean
  minimizeToTray: boolean
  notifyOnComplete: boolean
}>()

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void
  (e: 'complete'): void
  (e: 'openSignIn'): void
  (e: 'pickFolder'): void
  (e: 'updateQuality', mode: QualityMode): void
  (e: 'updateMinimizeToTray', enabled: boolean): void
  (e: 'updateNotifyOnComplete', enabled: boolean): void
}>()

const { t } = useI18n()

const dialogCardRef = ref<HTMLElement | null>(null)
const currentStep = ref<WizardStep>(1)
const stepDirection = ref<'forward' | 'backward'>('forward')

useDialogFocusTrap(() => props.modelValue, dialogCardRef, {
  onEscape: dismissAndComplete,
})

const stepProgressPercent = computed(() => (currentStep.value / 4) * 100)

const qualityMode = computed<QualityMode>(() => {
  if (props.saver) return 'saver'
  if (props.useQuota) return 'quota'
  return 'original'
})

const qualityDescription = computed(() => {
  switch (qualityMode.value) {
    case 'saver':
      return t('onboarding.qualitySaverDesc')
    case 'quota':
      return t('onboarding.qualityQuotaDesc')
    case 'original':
    default:
      return t('onboarding.qualityOriginalDesc')
  }
})

function folderRowCornerClasses(idx: number, total: number): string {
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

function nextStep() {
  if (currentStep.value < 4) {
    stepDirection.value = 'forward'
    currentStep.value = (currentStep.value + 1) as WizardStep
  }
}

function prevStep() {
  if (currentStep.value > 1) {
    stepDirection.value = 'backward'
    currentStep.value = (currentStep.value - 1) as WizardStep
  }
}

function dismissAndComplete() {
  emit('complete')
  emit('update:modelValue', false)
}

watch(
  () => props.modelValue,
  (open) => {
    if (open) {
      stepDirection.value = 'forward'
      currentStep.value = 1
    }
  },
)
</script>

<template>
  <Teleport to="body">
    <Transition name="m3-dialog-modal">
      <div
        v-if="modelValue"
        class="m3-dialog-wrapper fixed inset-0 z-50 grid place-items-center p-4 max-sm:p-0 select-none overflow-y-auto"
        style="--wails-draggable: none"
        @click.self="dismissAndComplete"
      >
        <div
          ref="dialogCardRef"
          tabindex="-1"
          class="m3-dialog-card m3-dialog-capped m3-dialog-fullscreen-compact max-sm:h-[100dvh] max-sm:max-h-[100dvh] max-sm:max-w-none max-sm:rounded-none relative flex flex-col w-full max-w-xl rounded-[var(--md-sys-shape-corner-extra-large)] bg-[var(--md-sys-color-surface-container-high)] overflow-hidden select-none outline-none focus-visible:outline-[3px] focus-visible:outline-[var(--md-sys-color-primary)]"
          role="dialog"
          aria-modal="true"
          aria-labelledby="onboarding-wizard-title"
          style="--wails-draggable: none"
        >
          <!-- Top Step Progress Header -->
          <div class="flex flex-col gap-3 px-6 pt-6 pb-3 shrink-0">
            <div class="flex items-center justify-between gap-3">
              <span
                class="m3-label-medium text-[var(--md-sys-color-on-surface-variant)]"
                data-testid="onboarding-step-label"
              >
                {{ t('onboarding.stepOf', { current: currentStep, total: 4 }) }}
              </span>

              <M3IconButton
                icon="close"
                variant="standard"
                size="s"
                :aria-label="t('onboarding.closeAria')"
                class="shrink-0"
                data-testid="onboarding-close-btn"
                @click="dismissAndComplete"
              />
            </div>

            <M3WavyProgress
              :value="stepProgressPercent"
              :max="100"
              role="progressbar"
              :aria-valuenow="currentStep"
              aria-valuemin="1"
              aria-valuemax="4"
              :aria-label="t('onboarding.stepProgressAria', { current: currentStep, total: 4 })"
              data-testid="onboarding-progress"
            />
          </div>

          <!-- Step Content Body -->
          <div class="m3-dialog-body flex-1 min-h-0 px-6 py-3 overflow-y-auto overflow-x-hidden">
            <Transition
              :name="stepDirection === 'forward' ? 'm3-shared-axis-x-forward' : 'm3-shared-axis-x-backward'"
              mode="out-in"
            >
              <!-- Step 1: Welcome & Unofficial Client Notice -->
              <div
                v-if="currentStep === 1"
                key="step-1"
                class="flex flex-col gap-4"
                data-testid="onboarding-step-1"
              >
                <div class="flex flex-col items-center text-center gap-3 pt-1">
                  <M3Shape
                    name="very-sunny"
                    :size="76"
                    tone="primary"
                  >
                    <div
                      class="flex size-[52px] items-center justify-center overflow-hidden rounded-full bg-[#13121d] shadow-sm ring-1 ring-white/15"
                    >
                      <LumenLogo
                        :size="76"
                        blade1-color="#38BDF8"
                        blade2-color="#60A5FA"
                        blade3-color="#818CF8"
                        blade4-color="#A78BFA"
                        center-color="#FFFFFF"
                      />
                    </div>
                  </M3Shape>
                  <div class="flex flex-col gap-1">
                    <h2
                      id="onboarding-wizard-title"
                      class="m3-headline-medium text-[var(--md-sys-color-on-surface)]"
                    >
                      {{ t('onboarding.welcomeTitle') }}
                    </h2>
                    <p class="m3-body-medium text-[var(--md-sys-color-on-surface-variant)] max-w-md mx-auto">
                      {{ t('onboarding.welcomeSubtitle') }}
                    </p>
                  </div>
                </div>

                <!-- Feature Highlights (Segmented M3E List) -->
                <div class="flex flex-col gap-1">
                  <div class="flex items-start gap-3 bg-[var(--md-sys-color-surface-container)] p-3.5 rounded-t-[var(--md-sys-shape-corner-medium)] rounded-b-[var(--md-sys-shape-corner-extra-small)]">
                    <div class="flex size-9 shrink-0 items-center justify-center rounded-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]">
                      <M3Icon
                        name="sync"
                        :size="20"
                      />
                    </div>
                    <div class="flex flex-col min-w-0">
                      <span class="m3-title-medium text-[var(--md-sys-color-on-surface)]">
                        {{ t('onboarding.featureSyncTitle') }}
                      </span>
                      <span class="m3-body-small text-[var(--md-sys-color-on-surface-variant)]">
                        {{ t('onboarding.featureSyncDesc') }}
                      </span>
                    </div>
                  </div>

                  <div class="flex items-start gap-3 bg-[var(--md-sys-color-surface-container)] p-3.5 rounded-[var(--md-sys-shape-corner-extra-small)]">
                    <div class="flex size-9 shrink-0 items-center justify-center rounded-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-tertiary-container)] text-[var(--md-sys-color-on-tertiary-container)]">
                      <M3Icon
                        name="motion_photos_on"
                        :size="20"
                      />
                    </div>
                    <div class="flex flex-col min-w-0">
                      <span class="m3-title-medium text-[var(--md-sys-color-on-surface)]">
                        {{ t('onboarding.featureLivePhotosTitle') }}
                      </span>
                      <span class="m3-body-small text-[var(--md-sys-color-on-surface-variant)]">
                        {{ t('onboarding.featureLivePhotosDesc') }}
                      </span>
                    </div>
                  </div>

                  <div class="flex items-start gap-3 bg-[var(--md-sys-color-surface-container)] p-3.5 rounded-t-[var(--md-sys-shape-corner-extra-small)] rounded-b-[var(--md-sys-shape-corner-medium)]">
                    <div class="flex size-9 shrink-0 items-center justify-center rounded-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-primary-container)] text-[var(--md-sys-color-on-primary-container)]">
                      <M3Icon
                        name="difference"
                        :size="20"
                      />
                    </div>
                    <div class="flex flex-col min-w-0">
                      <span class="m3-title-medium text-[var(--md-sys-color-on-surface)]">
                        {{ t('onboarding.featureDedupTitle') }}
                      </span>
                      <span class="m3-body-small text-[var(--md-sys-color-on-surface-variant)]">
                        {{ t('onboarding.featureDedupDesc') }}
                      </span>
                    </div>
                  </div>
                </div>

                <!-- Unofficial Client Warning Callout -->
                <div
                  class="flex items-start gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-warning-container)] text-[var(--md-sys-color-on-warning-container)] p-4"
                  role="note"
                  data-testid="onboarding-unofficial-callout"
                >
                  <M3Icon
                    name="warning"
                    :filled="true"
                    :size="20"
                    class="shrink-0 mt-0.5"
                  />
                  <div class="flex flex-col gap-0.5 min-w-0">
                    <span class="m3-title-medium !text-[var(--md-sys-color-on-warning-container)]">
                      {{ t('onboarding.unofficialNoticeTitle') }}
                    </span>
                    <p class="m3-body-small !text-[var(--md-sys-color-on-warning-container)] leading-relaxed">
                      {{ t('onboarding.unofficialNoticeDesc') }}
                    </p>
                  </div>
                </div>
              </div>

              <!-- Step 2: Sign In -->
              <div
                v-else-if="currentStep === 2"
                key="step-2"
                class="flex flex-col gap-4"
                data-testid="onboarding-step-2"
              >
                <div class="flex flex-col gap-1">
                  <h2
                    id="onboarding-wizard-title"
                    class="m3-headline-small text-[var(--md-sys-color-on-surface)]"
                  >
                    {{ t('onboarding.signInTitle') }}
                  </h2>
                  <p class="m3-body-medium text-[var(--md-sys-color-on-surface-variant)]">
                    {{ t('onboarding.signInSubtitle') }}
                  </p>
                </div>

                <!-- Signed-in Account Status List (M3E Segmented Grouped List) -->
                <div
                  v-if="accounts.length > 0"
                  class="flex flex-col gap-3"
                  data-testid="onboarding-accounts-connected"
                >
                  <div
                    class="flex flex-col gap-1"
                    role="list"
                  >
                    <div
                      v-for="email in accounts"
                      :key="email"
                      role="listitem"
                      class="flex items-center gap-3 bg-[var(--md-sys-color-surface-container)] px-3.5 py-2.5 rounded-[var(--md-sys-shape-corner-extra-small)] first:rounded-t-[var(--md-sys-shape-corner-medium)] last:rounded-b-[var(--md-sys-shape-corner-medium)]"
                    >
                      <div class="flex size-9 shrink-0 items-center justify-center rounded-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-success-container)] text-[var(--md-sys-color-on-success-container)]">
                        <M3Icon
                          name="check_circle"
                          :filled="true"
                          :size="20"
                        />
                      </div>
                      <div class="flex flex-col min-w-0 flex-1">
                        <span class="m3-body-medium font-mono text-[var(--md-sys-color-on-surface)] truncate">
                          {{ email }}
                        </span>
                        <span class="m3-body-small text-[var(--md-sys-color-on-surface-variant)]">
                          {{ t('onboarding.accountConnected') }}
                        </span>
                      </div>
                    </div>
                  </div>

                  <div class="pt-1">
                    <M3Button
                      variant="tonal"
                      size="s"
                      icon="person_add"
                      data-testid="onboarding-add-another-account-btn"
                      @click="emit('openSignIn')"
                    >
                      <span>{{ t('onboarding.addAnotherAccountBtn') }}</span>
                    </M3Button>
                  </div>
                </div>

                <!-- Sign In Invite Card -->
                <div
                  v-else
                  class="flex flex-col items-center text-center gap-4 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] p-6"
                  data-testid="onboarding-sign-in-invite"
                >
                  <M3Shape
                    name="6-sided-cookie"
                    :size="56"
                    tone="primary"
                  >
                    <M3Icon
                      name="account_circle"
                      :filled="true"
                      :size="28"
                    />
                  </M3Shape>
                  <p class="m3-body-medium text-[var(--md-sys-color-on-surface-variant)] max-w-sm">
                    {{ t('onboarding.signInPrompt') }}
                  </p>
                  <M3Button
                    variant="filled"
                    size="m"
                    icon="login"
                    data-testid="onboarding-sign-in-btn"
                    @click="emit('openSignIn')"
                  >
                    <span>{{ t('onboarding.signInBtn') }}</span>
                  </M3Button>
                  <M3Button
                    variant="text"
                    size="s"
                    data-testid="onboarding-skip-for-now-btn"
                    @click="nextStep"
                  >
                    <span>{{ t('onboarding.skipForNow') }}</span>
                  </M3Button>
                </div>
              </div>

              <!-- Step 3: Pick Initial Watched Folders -->
              <div
                v-else-if="currentStep === 3"
                key="step-3"
                class="flex flex-col gap-4"
                data-testid="onboarding-step-3"
              >
                <div class="flex flex-col gap-1">
                  <h2
                    id="onboarding-wizard-title"
                    class="m3-headline-small text-[var(--md-sys-color-on-surface)]"
                  >
                    {{ t('onboarding.foldersTitle') }}
                  </h2>
                  <p class="m3-body-medium text-[var(--md-sys-color-on-surface-variant)]">
                    {{ t('onboarding.foldersSubtitle') }}
                  </p>
                </div>

                <!-- Folder List -->
                <div
                  v-if="watchedFolders.length > 0"
                  class="flex flex-col gap-1"
                  role="list"
                  data-testid="onboarding-folder-list"
                >
                  <div
                    v-for="(folder, idx) in watchedFolders"
                    :key="folder"
                    role="listitem"
                    class="flex items-center gap-3 bg-[var(--md-sys-color-surface-container)] p-3.5"
                    :class="folderRowCornerClasses(idx, watchedFolders.length)"
                  >
                    <div class="flex size-9 shrink-0 items-center justify-center rounded-[var(--md-sys-shape-corner-small)] bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]">
                      <M3Icon
                        name="folder"
                        :filled="true"
                        :size="20"
                      />
                    </div>
                    <span class="m3-body-medium font-mono text-[var(--md-sys-color-on-surface)] truncate flex-1 min-w-0">
                      {{ folder }}
                    </span>
                  </div>
                </div>

                <!-- Friendly Empty Prompt -->
                <div
                  v-else
                  class="flex flex-col items-center text-center gap-3 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] p-6"
                  data-testid="onboarding-folders-empty"
                >
                  <M3Shape
                    name="8-leaf-clover"
                    :size="48"
                    tone="secondary"
                  >
                    <M3Icon
                      name="folder_open"
                      :size="24"
                    />
                  </M3Shape>
                  <p class="m3-body-medium text-[var(--md-sys-color-on-surface-variant)] max-w-sm">
                    {{ t('onboarding.foldersEmpty') }}
                  </p>
                </div>

                <div class="flex flex-wrap items-center justify-between gap-3 pt-1">
                  <M3Button
                    variant="tonal"
                    size="m"
                    icon="create_new_folder"
                    data-testid="onboarding-pick-folder-btn"
                    @click="emit('pickFolder')"
                  >
                    <span>{{ t('onboarding.addFolderBtn') }}</span>
                  </M3Button>
                  <span class="m3-body-small text-[var(--md-sys-color-on-surface-variant)]">
                    {{ t('onboarding.foldersOptionalHint') }}
                  </span>
                </div>
              </div>

              <!-- Step 4: Quality & Tray Preferences -->
              <div
                v-else
                key="step-4"
                class="flex flex-col gap-5"
                data-testid="onboarding-step-4"
              >
                <div class="flex flex-col gap-1">
                  <h2
                    id="onboarding-wizard-title"
                    class="m3-headline-small text-[var(--md-sys-color-on-surface)]"
                  >
                    {{ t('onboarding.prefsTitle') }}
                  </h2>
                  <p class="m3-body-medium text-[var(--md-sys-color-on-surface-variant)]">
                    {{ t('onboarding.prefsSubtitle') }}
                  </p>
                </div>

                <!-- Upload Quality Connected Button Group -->
                <div class="flex flex-col gap-2.5 rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] p-4">
                  <span class="m3-title-medium text-[var(--md-sys-color-on-surface)]">
                    {{ t('onboarding.qualityLabel') }}
                  </span>

                  <M3ButtonGroup
                    :connected="true"
                    class="w-full flex-wrap"
                    data-testid="onboarding-quality-group"
                  >
                    <M3Button
                      size="s"
                      :toggle="true"
                      :selected="qualityMode === 'original'"
                      :variant="qualityMode === 'original' ? 'tonal' : 'outlined'"
                      icon="high_quality"
                      class="flex-1 justify-center !px-3 !gap-1.5"
                      data-testid="onboarding-quality-original"
                      @click="emit('updateQuality', 'original')"
                    >
                      <span>{{ t('onboarding.qualityOriginal') }}</span>
                    </M3Button>

                    <M3Button
                      size="s"
                      :toggle="true"
                      :selected="qualityMode === 'saver'"
                      :variant="qualityMode === 'saver' ? 'tonal' : 'outlined'"
                      icon="compress"
                      class="flex-1 justify-center !px-3 !gap-1.5"
                      data-testid="onboarding-quality-saver"
                      @click="emit('updateQuality', 'saver')"
                    >
                      <span>{{ t('onboarding.qualitySaver') }}</span>
                    </M3Button>

                    <M3Button
                      size="s"
                      :toggle="true"
                      :selected="qualityMode === 'quota'"
                      :variant="qualityMode === 'quota' ? 'tonal' : 'outlined'"
                      icon="cloud"
                      class="flex-1 justify-center !px-3 !gap-1.5"
                      data-testid="onboarding-quality-quota"
                      @click="emit('updateQuality', 'quota')"
                    >
                      <span>{{ t('onboarding.qualityQuota') }}</span>
                    </M3Button>
                  </M3ButtonGroup>

                  <p class="m3-body-small text-[var(--md-sys-color-on-surface-variant)] leading-relaxed">
                    {{ qualityDescription }}
                  </p>
                </div>

                <!-- Segmented Switch Rows -->
                <div class="flex flex-col gap-1">
                  <div class="flex items-center justify-between gap-4 bg-[var(--md-sys-color-surface-container)] p-4 rounded-t-[var(--md-sys-shape-corner-medium)] rounded-b-[var(--md-sys-shape-corner-extra-small)]">
                    <div class="flex flex-col min-w-0 flex-1 pr-2">
                      <label
                        for="onboarding-tray-switch"
                        class="m3-title-medium text-[var(--md-sys-color-on-surface)] cursor-pointer"
                      >
                        {{ t('onboarding.minimizeToTray') }}
                      </label>
                      <span class="m3-body-small text-[var(--md-sys-color-on-surface-variant)] mt-0.5">
                        {{ t('onboarding.minimizeToTrayDesc') }}
                      </span>
                    </div>
                    <M3Switch
                      id="onboarding-tray-switch"
                      :model-value="minimizeToTray"
                      :aria-label="t('onboarding.minimizeToTray')"
                      class="shrink-0"
                      data-testid="onboarding-tray-switch"
                      @update:model-value="emit('updateMinimizeToTray', $event)"
                    />
                  </div>

                  <div class="flex items-center justify-between gap-4 bg-[var(--md-sys-color-surface-container)] p-4 rounded-t-[var(--md-sys-shape-corner-extra-small)] rounded-b-[var(--md-sys-shape-corner-medium)]">
                    <div class="flex flex-col min-w-0 flex-1 pr-2">
                      <label
                        for="onboarding-notify-switch"
                        class="m3-title-medium text-[var(--md-sys-color-on-surface)] cursor-pointer"
                      >
                        {{ t('onboarding.notifyOnComplete') }}
                      </label>
                      <span class="m3-body-small text-[var(--md-sys-color-on-surface-variant)] mt-0.5">
                        {{ t('onboarding.notifyOnCompleteDesc') }}
                      </span>
                    </div>
                    <M3Switch
                      id="onboarding-notify-switch"
                      :model-value="notifyOnComplete"
                      :aria-label="t('onboarding.notifyOnComplete')"
                      class="shrink-0"
                      data-testid="onboarding-notify-switch"
                      @update:model-value="emit('updateNotifyOnComplete', $event)"
                    />
                  </div>
                </div>
              </div>
            </Transition>
          </div>

          <!-- Footer Navigation -->
          <div class="px-6 py-4 bg-[var(--md-sys-color-surface-container)] flex flex-wrap items-center justify-between gap-3 shrink-0">
            <M3Button
              variant="text"
              size="s"
              data-testid="onboarding-skip-btn"
              @click="dismissAndComplete"
            >
              <span>{{ t('onboarding.skip') }}</span>
            </M3Button>

            <M3ButtonGroup>
              <M3Button
                v-if="currentStep > 1"
                variant="tonal"
                size="s"
                icon="arrow_back"
                data-testid="onboarding-back-btn"
                @click="prevStep"
              >
                <span>{{ t('onboarding.back') }}</span>
              </M3Button>

              <M3Button
                v-if="currentStep < 4"
                variant="filled"
                size="m"
                trailing-icon="arrow_forward"
                data-testid="onboarding-next-btn"
                @click="nextStep"
              >
                <span>{{ t('onboarding.next') }}</span>
              </M3Button>

              <M3Button
                v-else
                variant="filled"
                size="m"
                icon="check"
                data-testid="onboarding-get-started-btn"
                @click="dismissAndComplete"
              >
                <span>{{ t('onboarding.getStarted') }}</span>
              </M3Button>
            </M3ButtonGroup>
          </div>
        </div>
      </div>
    </Transition>
  </Teleport>
</template>

<style scoped>
.m3-headline-medium {
  font-family: var(--m3-font-sans);
  font-size: var(--md-sys-typescale-headline-medium-size);
  line-height: var(--md-sys-typescale-headline-medium-line-height);
  font-weight: var(--md-sys-typescale-headline-medium-emphasized-weight, 600);
  letter-spacing: var(--md-sys-typescale-headline-medium-emphasized-tracking, 0px);
  font-variation-settings: 'ROND' 100;
  font-optical-sizing: auto;
}
</style>
