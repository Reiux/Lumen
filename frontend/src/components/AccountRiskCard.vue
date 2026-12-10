<script setup lang="ts">
import { useI18n } from 'vue-i18n'
import M3Button from './ui/M3Button.vue'
import M3Icon from './ui/M3Icon.vue'
import M3Shape from './ui/M3Shape.vue'

const { t } = useI18n()
const acknowledged = defineModel<boolean>('modelValue', { default: false })

function acknowledge() {
  acknowledged.value = true
}
</script>

<template>
  <div
    class="m3-risk-card flex flex-col gap-3 rounded-[var(--md-sys-shape-corner-large-increased)] p-4 select-none"
    :class="[
      acknowledged
        ? 'bg-[var(--md-sys-color-surface-container)] text-[var(--md-sys-color-on-surface-variant)]'
        : 'bg-[var(--md-sys-color-warning-container)] text-[var(--md-sys-color-on-warning-container)] shadow-[var(--md-sys-elevation-level1)]'
    ]"
  >
    <div class="flex items-start gap-3">
      <M3Shape
        :name="acknowledged ? '4-leaf-clover' : 'soft-boom'"
        :size="40"
        :tone="acknowledged ? 'surface-high' : 'custom'"
        :color="acknowledged ? undefined : 'var(--md-sys-color-warning)'"
        :content-color="acknowledged ? 'var(--md-sys-color-primary)' : 'var(--md-sys-color-on-warning)'"
      >
        <M3Icon
          :name="acknowledged ? 'verified_user' : 'warning'"
          :filled="true"
          :size="20"
        />
      </M3Shape>

      <div class="flex flex-col gap-1.5 flex-1 min-w-0">
        <div class="flex items-center justify-between gap-2">
          <h3 class="m3-title-medium-emphasized">
            {{ t('riskNotice.headsUp') }}
          </h3>
          <span
            v-if="acknowledged"
            class="m3-label-small text-[var(--md-sys-color-primary)] flex items-center gap-1 shrink-0"
          >
            <M3Icon
              name="check"
              :size="14"
            />
            {{ t('riskNotice.acknowledged') }}
          </span>
        </div>

        <p
          class="m3-body-medium leading-relaxed"
          :class="!acknowledged && '!text-[var(--md-sys-color-on-warning-container)]'"
        >
          {{ t('riskNotice.warningText') }}
        </p>

        <div
          v-if="!acknowledged"
          class="pt-1.5 flex items-center gap-2"
        >
          <M3Button
            variant="filled"
            size="xs"
            icon="check"
            @click="acknowledge"
          >
            <span>{{ t('riskNotice.understand') }}</span>
          </M3Button>
        </div>
      </div>
    </div>
  </div>
</template>

<style scoped>
.m3-risk-card {
  transition:
    background-color var(--md-sys-motion-effects-fast),
    color var(--md-sys-motion-effects-fast);
}
</style>
