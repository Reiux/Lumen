<script setup lang="ts">
import { computed, ref } from 'vue'
import M3Icon from './M3Icon.vue'

interface Props {
  icon?: string
  selectedIcon?: string
  variant?: 'standard' | 'filled' | 'tonal' | 'outlined'
  size?: 'xs' | 's' | 'm' | 'l' | 'xl'
  width?: 'narrow' | 'default' | 'wide'
  shape?: 'round' | 'square'
  toggle?: boolean
  selected?: boolean
  destructive?: boolean
  disabled?: boolean
  ariaLabel?: string
  title?: string
  href?: string
  target?: string
}

const props = withDefaults(defineProps<Props>(), {
  icon: '',
  selectedIcon: undefined,
  variant: 'standard',
  size: 's',
  width: 'default',
  shape: 'round',
  toggle: false,
  selected: false,
  destructive: false,
  disabled: false,
  ariaLabel: undefined,
  title: undefined,
  href: undefined,
  target: undefined,
})

const emit = defineEmits<{
  (e: 'click', event: MouseEvent): void
  (e: 'update:selected', selected: boolean): void
  (e: 'change', selected: boolean): void
}>()

const iconBtnRef = ref<HTMLElement | null>(null)

const hasNativeCustomElement = computed(() => {
  return typeof customElements !== 'undefined' && Boolean(customElements.get('md-icon-button'))
})

const iconPx = computed(() => {
  switch (props.size) {
    case 'xs': return 20
    case 's':
    case 'm': return 24
    case 'l': return 32
    case 'xl': return 40
    default: return 24
  }
})

const activeIcon = computed(() => {
  if (props.toggle && props.selected && props.selectedIcon) {
    return props.selectedIcon
  }
  return props.icon
})

const destructiveStyle = computed((): Record<string, string> | undefined => {
  if (!props.destructive) return undefined
  switch (props.variant) {
    case 'filled':
      return {
        '--md-sys-color-primary': 'var(--md-sys-color-error)',
        '--md-sys-color-on-primary': 'var(--md-sys-color-on-error)',
        '--md-icon-button-content-color': 'var(--md-sys-color-on-error)',
      }
    case 'tonal':
      return {
        '--md-sys-color-secondary-container': 'var(--md-sys-color-error-container)',
        '--md-sys-color-on-secondary-container': 'var(--md-sys-color-on-error-container)',
        '--md-icon-button-content-color': 'var(--md-sys-color-on-error-container)',
      }
    case 'outlined':
      return {
        '--md-icon-button-content-color': 'var(--md-sys-color-error)',
        '--md-icon-button-outline-color': 'var(--md-sys-color-error)',
      }
    case 'standard':
    default:
      return {
        '--md-icon-button-content-color': 'var(--md-sys-color-error)',
        '--md-sys-color-on-surface-variant': 'var(--md-sys-color-error)',
        '--md-sys-color-primary': 'var(--md-sys-color-error)',
      }
  }
})

function onClick(e: MouseEvent) {
  if (props.disabled) {
    e.stopPropagation()
    e.preventDefault()
    return
  }
  emit('click', e)
  if (props.toggle && !hasNativeCustomElement.value) {
    const next = !props.selected
    emit('update:selected', next)
    emit('change', next)
  }
}

function onChange(e: Event) {
  if (props.disabled || !props.toggle) return
  const customEvent = e as CustomEvent<{ selected?: boolean }>
  const next = customEvent.detail?.selected ?? Boolean((e.target as unknown as { selected?: boolean })?.selected)
  emit('update:selected', next)
  emit('change', next)
}

defineExpose({
  focus: (options?: Parameters<HTMLElement['focus']>[0]) => iconBtnRef.value?.focus(options),
  click: () => iconBtnRef.value?.click(),
})
</script>

<template>
  <md-icon-button
    ref="iconBtnRef"
    class="m3e-icon-button select-none"
    :class="[destructive && 'is-destructive']"
    :variant="variant"
    :size="size"
    :width="width !== 'default' ? width : undefined"
    :shape="shape !== 'round' ? shape : undefined"
    :icon="icon || undefined"
    :selected-icon="selectedIcon || undefined"
    :toggle="toggle || undefined"
    :selected="(toggle && selected) || undefined"
    :disabled="disabled || undefined"
    :aria-label="ariaLabel || title || icon || undefined"
    :title="title || undefined"
    :href="href || undefined"
    :target="target || undefined"
    :style="destructiveStyle"
    @click="onClick"
    @change="onChange"
  >
    <slot>
      <M3Icon
        v-if="!hasNativeCustomElement && activeIcon"
        :name="activeIcon"
        :size="iconPx"
        :filled="Boolean(toggle && selected)"
      />
    </slot>
  </md-icon-button>
</template>

<style scoped>
.m3e-icon-button {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  min-width: 48px;
  min-height: 48px;
  vertical-align: middle;
  cursor: pointer;
}

.m3e-icon-button[disabled] {
  cursor: not-allowed;
}

.m3e-icon-button.is-destructive {
  color: var(--md-icon-button-content-color, var(--md-sys-color-error));
}
</style>
