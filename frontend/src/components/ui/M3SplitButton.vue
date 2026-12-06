<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import M3Icon from './M3Icon.vue'

export interface M3SplitButtonItemObject {
  label: string
  icon?: string
  trailing?: string
  disabled?: boolean
  value?: string
  destructive?: boolean
}

export type M3SplitButtonItem = string | M3SplitButtonItemObject

export interface M3SplitButtonMenuSelectDetail {
  index: number
  label: string
  value?: string
  item?: M3SplitButtonItemObject
}

interface Props {
  items: M3SplitButtonItem[]
  variant?: 'filled' | 'tonal' | 'elevated' | 'outlined'
  size?: 'xs' | 's' | 'm' | 'l' | 'xl'
  label?: string
  icon?: string
  menuLabel?: string
  open?: boolean
  spacing?: number
  disabled?: boolean
  destructive?: boolean
}

const props = withDefaults(defineProps<Props>(), {
  variant: 'filled',
  size: 's',
  label: 'Action',
  icon: '',
  menuLabel: 'More options',
  open: undefined,
  spacing: 2,
  disabled: false,
  destructive: false,
})

const emit = defineEmits<{
  (e: 'action', detail: { label: string }): void
  (e: 'menuSelect', detail: M3SplitButtonMenuSelectDetail): void
  (e: 'update:open', open: boolean): void
  (e: 'expandedChange', open: boolean): void
}>()

const splitRef = ref<HTMLElement | null>(null)
const fallbackOpen = ref(false)

const hasNativeCustomElement = computed(() => {
  return typeof customElements !== 'undefined' && Boolean(customElements.get('md-split-button'))
})

const normalizedItems = computed<M3SplitButtonItemObject[]>(() => {
  return props.items.map((item) => {
    if (typeof item === 'string') {
      return { label: item }
    }
    return item
  })
})

const serializedItems = computed(() => {
  return JSON.stringify(
    normalizedItems.value.map((item) => ({
      icon: item.icon || '',
      label: item.label,
      trailing: item.trailing,
      disabled: Boolean(item.disabled),
    })),
  )
})

const isEffectiveOpen = computed(() => {
  return props.open !== undefined ? props.open : fallbackOpen.value
})

const destructiveStyle = computed((): Record<string, string> | undefined => {
  if (!props.destructive) return undefined
  switch (props.variant) {
    case 'filled':
      return {
        '--md-sys-color-primary': 'var(--md-sys-color-error)',
        '--md-sys-color-on-primary': 'var(--md-sys-color-on-error)',
      }
    case 'tonal':
      return {
        '--md-sys-color-secondary-container': 'var(--md-sys-color-error-container)',
        '--md-sys-color-on-secondary-container': 'var(--md-sys-color-on-error-container)',
      }
    case 'elevated':
    case 'outlined':
      return {
        '--md-sys-color-primary': 'var(--md-sys-color-error)',
        '--md-sys-color-on-surface-variant': 'var(--md-sys-color-error)',
        '--md-sys-color-outline-variant': 'var(--md-sys-color-error)',
      }
    default:
      return undefined
  }
})

function syncNativeOpen() {
  if (!hasNativeCustomElement.value) return
  const el = splitRef.value as (HTMLElement & { open?: boolean }) | null
  if (!el || props.open === undefined) return
  el.open = props.open
}

function onNativeAction(e: Event) {
  if (props.disabled) return
  const customEvent = e as CustomEvent<{ label?: string }>
  emit('action', { label: customEvent.detail?.label ?? props.label })
}

function onNativeMenuSelect(e: Event) {
  if (props.disabled) return
  const customEvent = e as CustomEvent<{ index?: number; label?: string }>
  const index = customEvent.detail?.index ?? -1
  const item = index >= 0 ? normalizedItems.value[index] : undefined
  emit('menuSelect', {
    index,
    label: customEvent.detail?.label ?? item?.label ?? '',
    value: item?.value,
    item,
  })
}

function onNativeExpandedChange(e: Event) {
  const customEvent = e as CustomEvent<{ expanded?: boolean }>
  const expanded = Boolean(customEvent.detail?.expanded)
  fallbackOpen.value = expanded
  emit('update:open', expanded)
  emit('expandedChange', expanded)
}

function onFallbackAction() {
  if (props.disabled) return
  if (isEffectiveOpen.value) {
    close()
  }
  emit('action', { label: props.label })
}

function onFallbackToggle() {
  if (props.disabled) return
  toggle()
}

function onFallbackSelect(idx: number) {
  if (props.disabled) return
  const item = normalizedItems.value[idx]
  if (!item || item.disabled) return
  close()
  emit('menuSelect', {
    index: idx,
    label: item.label,
    value: item.value,
    item,
  })
}

function openMenu() {
  if (props.disabled) return
  if (hasNativeCustomElement.value) {
    ;(splitRef.value as (HTMLElement & { openMenu?: () => void }) | null)?.openMenu?.()
  } else {
    fallbackOpen.value = true
    emit('update:open', true)
    emit('expandedChange', true)
  }
}

function close() {
  if (hasNativeCustomElement.value) {
    ;(splitRef.value as (HTMLElement & { close?: () => void }) | null)?.close?.()
  } else {
    fallbackOpen.value = false
    emit('update:open', false)
    emit('expandedChange', false)
  }
}

function toggle() {
  if (props.disabled) return
  if (hasNativeCustomElement.value) {
    ;(splitRef.value as (HTMLElement & { toggle?: () => void }) | null)?.toggle?.()
  } else if (isEffectiveOpen.value) {
    close()
  } else {
    openMenu()
  }
}

function handleOutsideClick(e: Event) {
  if (!isEffectiveOpen.value || hasNativeCustomElement.value) return
  const target = e.target as Node | null
  if (target && splitRef.value && !splitRef.value.contains(target)) {
    close()
  }
}

watch(() => props.open, () => {
  syncNativeOpen()
})

onMounted(() => {
  syncNativeOpen()
  window.addEventListener('pointerdown', handleOutsideClick, true)
})

onUnmounted(() => {
  window.removeEventListener('pointerdown', handleOutsideClick, true)
})

defineExpose({
  openMenu,
  close,
  toggle,
})
</script>

<template>
  <md-split-button
    ref="splitRef"
    class="m3e-split-button relative inline-block select-none"
    :class="[destructive && 'is-destructive']"
    :variant="variant"
    :size="size"
    :label="label"
    :icon="icon"
    :menu-label="menuLabel"
    :items="serializedItems"
    :spacing="spacing"
    :open="open || undefined"
    :disabled="disabled || undefined"
    :style="destructiveStyle"
    @action="onNativeAction"
    @menu-select="onNativeMenuSelect"
    @expanded-change="onNativeExpandedChange"
  >
    <!-- Fallback controls rendered only when md-split-button custom element is not registered (e.g. jsdom unit tests) -->
    <div
      v-if="!hasNativeCustomElement"
      class="m3e-split-button__fallback inline-flex items-stretch"
      :style="{ gap: `${spacing}px` }"
    >
      <button
        type="button"
        class="m3e-split-button__lead inline-flex items-center gap-2 rounded-l-full rounded-r-[4px] px-4 min-h-10 m3-label-large"
        :disabled="disabled"
        @click.stop="onFallbackAction"
      >
        <M3Icon
          v-if="icon"
          :name="icon"
          :size="20"
        />
        <span>{{ label }}</span>
      </button>
      <button
        type="button"
        class="m3e-split-button__trail inline-flex items-center justify-center rounded-r-full rounded-l-[4px] px-3 min-h-10 min-w-12"
        :aria-label="menuLabel"
        aria-haspopup="menu"
        :aria-expanded="isEffectiveOpen"
        :disabled="disabled"
        @click.stop="onFallbackToggle"
      >
        <M3Icon
          name="keyboard_arrow_down"
          :size="22"
          :class="isEffectiveOpen && 'rotate-180'"
        />
      </button>
      <div
        v-if="isEffectiveOpen"
        role="menu"
        :aria-label="menuLabel"
        class="m3e-split-button__menu fixed z-[1000] min-w-44 rounded-[var(--md-sys-shape-corner-extra-small)] bg-[var(--md-sys-color-surface-container)] py-2 shadow-[var(--md-sys-elevation-level2)]"
      >
        <button
          v-for="(item, idx) in normalizedItems"
          :key="`${item.label}-${idx}`"
          type="button"
          role="menuitem"
          :disabled="item.disabled"
          class="flex w-full min-h-12 items-center gap-3 px-3 text-left m3-label-large"
          :class="item.destructive && 'text-[var(--md-sys-color-error)]'"
          @click.stop="onFallbackSelect(idx)"
        >
          <M3Icon
            v-if="item.icon"
            :name="item.icon"
            :size="20"
          />
          <span class="flex-1 truncate">{{ item.label }}</span>
          <span
            v-if="item.trailing"
            class="m3-body-small text-[var(--md-sys-color-on-surface-variant)]"
          >
            {{ item.trailing }}
          </span>
        </button>
      </div>
    </div>
  </md-split-button>
</template>

<style scoped>
.m3e-split-button {
  display: inline-block;
  vertical-align: middle;
}
</style>
