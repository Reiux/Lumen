<script setup lang="ts">
import { onMounted, ref, watch } from 'vue'

interface Props {
  modelValue?: boolean
  indeterminate?: boolean
  disabled?: boolean
  error?: boolean
  ariaLabel?: string
  id?: string
  name?: string
  value?: string
  required?: boolean
}

const props = withDefaults(defineProps<Props>(), {
  modelValue: false,
  indeterminate: false,
  disabled: false,
  error: false,
  ariaLabel: undefined,
  id: undefined,
  name: undefined,
  value: undefined,
  required: false,
})

const emit = defineEmits<{
  (e: 'update:modelValue', value: boolean): void
  (e: 'change', value: boolean): void
}>()

const checkboxRef = ref<HTMLElement | null>(null)

function syncElementProperties() {
  const el = checkboxRef.value as (HTMLElement & { checked?: boolean; indeterminate?: boolean }) | null
  if (!el) return
  el.checked = props.modelValue
  el.indeterminate = props.indeterminate
  const hasNative = typeof customElements !== 'undefined' && Boolean(customElements.get('md-checkbox'))
  if (!hasNative) {
    el.toggleAttribute('checked', props.modelValue)
    el.toggleAttribute('indeterminate', props.indeterminate)
  }
}

function onChange(e: Event) {
  if (props.disabled) return
  const customEvent = e as CustomEvent<{ checked?: boolean }>
  const next = customEvent.detail?.checked ?? Boolean((e.target as unknown as { checked?: boolean })?.checked)
  emit('update:modelValue', next)
  emit('change', next)
}

function onClick(e: MouseEvent) {
  if (props.disabled) {
    e.stopPropagation()
    e.preventDefault()
    return
  }
  const hasNative = typeof customElements !== 'undefined' && Boolean(customElements.get('md-checkbox'))
  if (hasNative) return

  const next = props.indeterminate ? true : !props.modelValue
  const el = checkboxRef.value as (HTMLElement & { checked?: boolean; indeterminate?: boolean }) | null
  if (el) {
    el.indeterminate = false
    el.checked = next
  }
  emit('update:modelValue', next)
  emit('change', next)
}

watch(() => [props.modelValue, props.indeterminate], () => {
  syncElementProperties()
})

onMounted(() => {
  syncElementProperties()
})

defineExpose({
  focus: (options?: Parameters<HTMLElement['focus']>[0]) => checkboxRef.value?.focus(options),
})
</script>

<template>
  <md-checkbox
    :id="id"
    ref="checkboxRef"
    class="m3e-checkbox select-none"
    :checked="modelValue || undefined"
    :indeterminate="indeterminate || undefined"
    :disabled="disabled || undefined"
    :error="error || undefined"
    :required="required || undefined"
    :name="name || undefined"
    :value="value || undefined"
    :aria-label="ariaLabel || undefined"
    @change="onChange"
    @click="onClick"
  />
</template>

<style scoped>
.m3e-checkbox {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  min-width: 48px;
  min-height: 48px;
  vertical-align: middle;
  cursor: pointer;
}

.m3e-checkbox[disabled] {
  cursor: not-allowed;
}
</style>
