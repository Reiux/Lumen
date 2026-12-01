<script setup lang="ts">
import { computed, ref } from 'vue'

interface Props {
  variant?: 'surface' | 'primary' | 'secondary' | 'tertiary' | 'extended'
  color?:
    | 'primary'
    | 'secondary'
    | 'tertiary'
    | 'primary-container'
    | 'secondary-container'
    | 'tertiary-container'
    | 'surface'
  size?: 'small' | 'baseline' | 'medium' | 'large'
  icon?: string
  label?: string
  expanded?: boolean
  lowered?: boolean
  disabled?: boolean
  ariaLabel?: string
}

const props = withDefaults(defineProps<Props>(), {
  variant: 'surface',
  color: 'primary-container',
  size: 'baseline',
  icon: 'add',
  label: '',
  expanded: undefined,
  lowered: false,
  disabled: false,
  ariaLabel: undefined,
})

const emit = defineEmits<{
  (e: 'click', event: MouseEvent): void
}>()

const fabRef = ref<HTMLElement | null>(null)

const expandedAttr = computed(() => {
  if (props.expanded === false) return 'false'
  if (props.expanded === true || props.variant === 'extended' || Boolean(props.label)) {
    return ''
  }
  return undefined
})

function onClick(e: MouseEvent) {
  if (props.disabled) {
    e.stopPropagation()
    e.preventDefault()
    return
  }
  emit('click', e)
}

defineExpose({
  focus: (options?: Parameters<HTMLElement['focus']>[0]) => fabRef.value?.focus(options),
})
</script>

<template>
  <md-fab
    ref="fabRef"
    class="m3e-fab select-none"
    :variant="variant"
    :color="color"
    :size="size"
    :icon="icon"
    :label="label || undefined"
    :expanded.attr="expandedAttr"
    :lowered="lowered || undefined"
    :disabled="disabled || undefined"
    :aria-label="ariaLabel || label || icon || 'Action'"
    @click="onClick"
  />
</template>

<style scoped>
.m3e-fab {
  display: inline-block;
  vertical-align: middle;
}
</style>
