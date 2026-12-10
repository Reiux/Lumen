<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue'

interface Props {
  variant?: 'filter' | 'input' | 'assist' | 'suggestion'
  selected?: boolean
  icon?: string
  trailingIcon?: string
  removable?: boolean
  disabled?: boolean
  elevated?: boolean
  expressive?: boolean
  label?: string
  ariaLabel?: string
}

const props = withDefaults(defineProps<Props>(), {
  variant: 'assist',
  selected: false,
  icon: undefined,
  trailingIcon: undefined,
  removable: undefined,
  disabled: false,
  elevated: false,
  expressive: true,
  label: undefined,
  ariaLabel: undefined,
})

const emit = defineEmits<{
  (e: 'click', event: MouseEvent): void
  (e: 'update:selected', selected: boolean): void
  (e: 'change', selected: boolean): void
  (e: 'remove'): void
}>()

const chipRef = ref<HTMLElement | null>(null)

const isToggleVariant = computed(() => props.variant === 'filter' || props.variant === 'input')

const removableAttr = computed(() => {
  if (props.removable === undefined) return undefined
  return props.removable ? '' : 'false'
})

function syncSelectedProperty() {
  const el = chipRef.value as (HTMLElement & { selected?: boolean }) | null
  if (!el) return
  el.selected = props.selected
}

function onClick(e: MouseEvent) {
  if (props.disabled) {
    e.stopPropagation()
    e.preventDefault()
    return
  }
  emit('click', e)
  const hasNative = typeof customElements !== 'undefined' && Boolean(customElements.get('md-chip'))
  if (!hasNative && isToggleVariant.value) {
    const next = !props.selected
    const el = chipRef.value as (HTMLElement & { selected?: boolean }) | null
    if (el) {
      el.selected = next
    }
    emit('update:selected', next)
    emit('change', next)
  }
}

function onChange(e: Event) {
  if (props.disabled) return
  const customEvent = e as CustomEvent<{ selected?: boolean }>
  const next = customEvent.detail?.selected ?? Boolean((e.target as unknown as { selected?: boolean })?.selected)
  emit('update:selected', next)
  emit('change', next)
}

function onRemove(e: Event) {
  // Keep Vue in control of chip list state; prevent <md-chip> from removing its own DOM node directly.
  e.preventDefault()
  if (props.disabled) return
  emit('remove')
}

watch(() => props.selected, () => {
  syncSelectedProperty()
})

onMounted(() => {
  syncSelectedProperty()
})

defineExpose({
  focus: (options?: Parameters<HTMLElement['focus']>[0]) => chipRef.value?.focus(options),
})
</script>

<template>
  <md-chip
    ref="chipRef"
    class="m3e-chip select-none"
    :variant="variant"
    :selected="selected || undefined"
    :icon="icon || undefined"
    :trailing-icon="trailingIcon || undefined"
    :removable="removableAttr"
    :disabled="disabled || undefined"
    :elevated="elevated || undefined"
    :expressive="expressive ? 'true' : 'false'"
    :label="label || undefined"
    :aria-label="ariaLabel || label || undefined"
    @click="onClick"
    @change="onChange"
    @remove="onRemove"
  >
    <slot />
  </md-chip>
</template>

<style scoped>
.m3e-chip {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  min-width: 48px;
  min-height: 48px;
  vertical-align: middle;
}
</style>
