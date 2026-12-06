<script setup lang="ts">
import { nextTick, onMounted, onUnmounted, ref, watch } from 'vue'

interface Props {
  modelValue: number
  min?: number
  max?: number
  step?: number
  stops?: boolean
  labeled?: boolean
  disabled?: boolean
  id?: string
  ariaLabel?: string
  valueFormatter?: (value: number) => string
}

const props = withDefaults(defineProps<Props>(), {
  min: 0,
  max: 100,
  step: 1,
  stops: false,
  labeled: false,
  disabled: false,
  id: undefined,
  ariaLabel: undefined,
  valueFormatter: undefined,
})

const emit = defineEmits<{
  (e: 'update:modelValue', value: number): void
  (e: 'change', value: number): void
}>()

const sliderRef = ref<HTMLElement | null>(null)
let tooltipObserver: MutationObserver | null = null

function syncFormattedDisplay(explicitVal?: number) {
  if (!props.valueFormatter || !sliderRef.value) return
  const root = sliderRef.value.shadowRoot
  if (!root) return

  const raw = explicitVal ?? Number((sliderRef.value as unknown as { value?: number }).value ?? props.modelValue)
  const currentVal = Number.isFinite(raw) ? raw : props.modelValue
  const formatted = props.valueFormatter(currentVal)

  const tooltip = root.querySelector('.thumb:not(.range-start-thumb) .tooltip')
  if (tooltip && tooltip.textContent !== formatted) {
    tooltip.textContent = formatted
  }

  const sliderRoot = root.querySelector('.slider-root')
  if (sliderRoot && sliderRoot.getAttribute('aria-valuetext') !== formatted) {
    sliderRoot.setAttribute('aria-valuetext', formatted)
  }
}

function attachTooltipObserver() {
  tooltipObserver?.disconnect()
  tooltipObserver = null
  if (!props.valueFormatter || !sliderRef.value?.shadowRoot) return
  const tooltip = sliderRef.value.shadowRoot.querySelector('.thumb:not(.range-start-thumb) .tooltip')
  if (!tooltip || typeof MutationObserver === 'undefined') return

  tooltipObserver = new MutationObserver(() => {
    syncFormattedDisplay()
  })
  tooltipObserver.observe(tooltip, {
    childList: true,
    characterData: true,
    subtree: true,
  })
}

function onInput(e: Event) {
  const customEvent = e as CustomEvent<{ value: number }>
  const val = customEvent.detail?.value ?? Number((e.target as unknown as { value: number })?.value)
  emit('update:modelValue', val)
  syncFormattedDisplay(val)
}

function onChange(e: Event) {
  const customEvent = e as CustomEvent<{ value: number }>
  const val = customEvent.detail?.value ?? Number((e.target as unknown as { value: number })?.value)
  emit('update:modelValue', val)
  emit('change', val)
  syncFormattedDisplay(val)
}

watch(
  () => props.modelValue,
  async (val) => {
    if (sliderRef.value) {
      ;(sliderRef.value as unknown as { value: number }).value = val
      await nextTick()
      syncFormattedDisplay(val)
    }
  }
)

watch(
  () => props.valueFormatter,
  async () => {
    await nextTick()
    attachTooltipObserver()
    syncFormattedDisplay()
  }
)

onMounted(async () => {
  if (sliderRef.value) {
    ;(sliderRef.value as unknown as { value: number }).value = props.modelValue
  }
  await nextTick()
  attachTooltipObserver()
  syncFormattedDisplay(props.modelValue)
})

onUnmounted(() => {
  tooltipObserver?.disconnect()
  tooltipObserver = null
})
</script>

<template>
  <md-slider
    :id="id"
    ref="sliderRef"
    :value="modelValue"
    :min="min"
    :max="max"
    :step="step"
    :stops="stops || undefined"
    :labeled="labeled || undefined"
    :disabled="disabled || undefined"
    :aria-label="ariaLabel"
    class="m3e-slider w-full cursor-pointer select-none"
    :class="!stops && 'm3e-slider--no-stops'"
    @input="onInput"
    @change="onChange"
  />
</template>

<style scoped>
.m3e-slider {
  display: block;
}

md-slider.m3e-slider.m3e-slider--no-stops {
  --md-slider-active-tick-color: transparent;
  --md-slider-inactive-tick-color: transparent;
}
</style>
