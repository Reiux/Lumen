<script setup lang="ts">
import { onMounted, onUnmounted, ref, watch } from 'vue'

interface Props {
  value?: number
  max?: number
  indeterminate?: boolean
}

const props = withDefaults(defineProps<Props>(), {
  value: 0,
  max: 100,
  indeterminate: false,
})

const progRef = ref<HTMLElement | null>(null)
const noWave = ref(false)
let attrObserver: MutationObserver | null = null

function syncNoWave() {
  if (typeof document === 'undefined') return
  noWave.value = document.documentElement.hasAttribute('data-nowave')
}

watch(
  () => props.value,
  (val) => {
    if (progRef.value) {
      ;(progRef.value as unknown as { value: number }).value = val
    }
  }
)

onMounted(() => {
  syncNoWave()
  if (typeof document !== 'undefined' && typeof MutationObserver !== 'undefined') {
    attrObserver = new MutationObserver(() => syncNoWave())
    attrObserver.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ['data-nowave'],
    })
  }
  if (progRef.value) {
    ;(progRef.value as unknown as { value: number }).value = props.value
  }
})

onUnmounted(() => {
  attrObserver?.disconnect()
  attrObserver = null
})
</script>

<template>
  <div class="m3e-wavy-wrapper w-full overflow-hidden select-none">
    <md-progress-indicator
      ref="progRef"
      type="linear"
      :variant="noWave ? 'standard' : 'wavy'"
      :value="value"
      :max="max"
      :indeterminate="indeterminate || undefined"
      class="m3e-progress w-full"
    />
  </div>
</template>

<style scoped>
.m3e-wavy-wrapper {
  display: block;
  min-height: 12px;
}
.m3e-progress {
  display: block;
  width: 100%;
}
</style>
