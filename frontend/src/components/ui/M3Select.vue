<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import M3Icon from './M3Icon.vue'

export interface M3SelectOption<T extends string | number = string | number> {
  value: T
  label: string
  disabled?: boolean
}

interface Props {
  modelValue: string | number
  options: M3SelectOption[]
  placeholder?: string
  disabled?: boolean
  id?: string
  ariaLabel?: string
  surfaceTone?: 'high' | 'highest'
}

const props = withDefaults(defineProps<Props>(), {
  placeholder: '',
  disabled: false,
  id: undefined,
  ariaLabel: undefined,
  surfaceTone: 'high',
})

const emit = defineEmits<{
  (e: 'update:modelValue', value: string | number): void
  (e: 'change', value: string | number): void
}>()

const isOpen = ref(false)
const highlightedIndex = ref(-1)
const triggerRef = ref<HTMLButtonElement | null>(null)
const listboxRef = ref<HTMLDivElement | null>(null)
const menuStyle = ref<{
  top: string
  left: string
  minWidth: string
  maxHeight: string
  transformOrigin: string
}>({
  top: '0px',
  left: '0px',
  minWidth: '160px',
  maxHeight: '280px',
  transformOrigin: 'top left',
})

const uid = Math.random().toString(36).slice(2, 9)
const listboxId = computed(() => `${props.id || `m3-select-${uid}`}-listbox`)

function optionId(index: number): string {
  return `${listboxId.value}-opt-${index}`
}

const selectedOption = computed(() => {
  return props.options.find((o) => o.value === props.modelValue)
})

const displayLabel = computed(() => {
  return selectedOption.value?.label ?? props.placeholder
})

const activeOptionId = computed(() => {
  if (!isOpen.value || highlightedIndex.value < 0) return undefined
  return optionId(highlightedIndex.value)
})

function findSelectedOrFirstEnabled(): number {
  const selectedIdx = props.options.findIndex((o) => o.value === props.modelValue && !o.disabled)
  if (selectedIdx >= 0) return selectedIdx
  return props.options.findIndex((o) => !o.disabled)
}

function findNextEnabled(start: number, delta: 1 | -1): number {
  const len = props.options.length
  if (len === 0) return -1
  let idx = start
  for (let step = 0; step < len; step++) {
    idx = (idx + delta + len) % len
    if (!props.options[idx]?.disabled) return idx
  }
  return -1
}

function calculatePosition() {
  if (!triggerRef.value || typeof window === 'undefined') return
  const rect = triggerRef.value.getBoundingClientRect()
  const viewportWidth = window.innerWidth || 1024
  const viewportHeight = window.innerHeight || 768
  const gap = 4
  const margin = 8

  const measuredWidth = listboxRef.value?.offsetWidth || 0
  const minWidth = Math.max(rect.width, 140)
  const menuWidth = Math.max(measuredWidth, minWidth)

  let left = rect.left
  if (left + menuWidth > viewportWidth - margin) {
    left = Math.max(margin, viewportWidth - margin - menuWidth)
  }
  if (left < margin) {
    left = margin
  }

  const spaceBelow = viewportHeight - rect.bottom - gap - margin
  const spaceAbove = rect.top - gap - margin
  const estimatedHeight = Math.min(props.options.length * 48 + 12, 280)
  const naturalHeight = Math.min(listboxRef.value?.scrollHeight || estimatedHeight, 280)

  let top = rect.bottom + gap
  let maxHeight = Math.max(120, Math.min(280, spaceBelow))
  let transformOrigin = 'top left'

  if (spaceBelow < Math.min(naturalHeight, 180) && spaceAbove > spaceBelow) {
    maxHeight = Math.max(120, Math.min(280, spaceAbove))
    const usedHeight = Math.min(naturalHeight, maxHeight)
    top = Math.max(margin, rect.top - gap - usedHeight)
    transformOrigin = 'bottom left'
  }

  menuStyle.value = {
    top: `${Math.round(top)}px`,
    left: `${Math.round(left)}px`,
    minWidth: `${Math.round(minWidth)}px`,
    maxHeight: `${Math.round(maxHeight)}px`,
    transformOrigin,
  }
}

async function openMenu(initialIndex?: number) {
  if (props.disabled || isOpen.value) return
  highlightedIndex.value = initialIndex !== undefined ? initialIndex : findSelectedOrFirstEnabled()
  calculatePosition()
  isOpen.value = true
  await nextTick()
  calculatePosition()
  listboxRef.value?.focus({ preventScroll: true })
  scrollHighlightedIntoView()
}

function closeMenu(restoreFocus = true) {
  if (!isOpen.value) return
  isOpen.value = false
  highlightedIndex.value = -1
  if (restoreFocus) {
    triggerRef.value?.focus({ preventScroll: true })
  }
}

function toggleMenu() {
  if (isOpen.value) {
    closeMenu(true)
  } else {
    void openMenu()
  }
}

function selectOption(option: M3SelectOption) {
  if (option.disabled) return
  const changed = option.value !== props.modelValue
  emit('update:modelValue', option.value)
  if (changed) {
    emit('change', option.value)
  }
  closeMenu(true)
}

function scrollHighlightedIntoView() {
  if (highlightedIndex.value < 0 || !listboxRef.value) return
  const el = listboxRef.value.querySelector<HTMLElement>(`#${CSS.escape(optionId(highlightedIndex.value))}`)
  el?.scrollIntoView?.({ block: 'nearest' })
}

function onTriggerKeydown(e: KeyboardEvent) {
  if (props.disabled) return
  if (e.key === 'ArrowDown') {
    e.preventDefault()
    void openMenu(findSelectedOrFirstEnabled())
  } else if (e.key === 'ArrowUp') {
    e.preventDefault()
    const last = findNextEnabled(0, -1)
    void openMenu(last >= 0 ? last : findSelectedOrFirstEnabled())
  } else if (e.key === 'Enter' || e.key === ' ') {
    e.preventDefault()
    toggleMenu()
  } else if (e.key === 'Escape' && isOpen.value) {
    e.preventDefault()
    closeMenu(true)
  }
}

function onListboxKeydown(e: KeyboardEvent) {
  if (e.key === 'ArrowDown') {
    e.preventDefault()
    highlightedIndex.value = findNextEnabled(
      highlightedIndex.value < 0 ? -1 : highlightedIndex.value,
      1,
    )
    scrollHighlightedIntoView()
  } else if (e.key === 'ArrowUp') {
    e.preventDefault()
    highlightedIndex.value = findNextEnabled(
      highlightedIndex.value < 0 ? 0 : highlightedIndex.value,
      -1,
    )
    scrollHighlightedIntoView()
  } else if (e.key === 'Home') {
    e.preventDefault()
    highlightedIndex.value = props.options.findIndex((o) => !o.disabled)
    scrollHighlightedIntoView()
  } else if (e.key === 'End') {
    e.preventDefault()
    let idx = -1
    for (let i = props.options.length - 1; i >= 0; i--) {
      if (!props.options[i]?.disabled) {
        idx = i
        break
      }
    }
    highlightedIndex.value = idx
    scrollHighlightedIntoView()
  } else if (e.key === 'Enter' || e.key === ' ') {
    e.preventDefault()
    const opt = props.options[highlightedIndex.value]
    if (opt && !opt.disabled) {
      selectOption(opt)
    }
  } else if (e.key === 'Escape') {
    e.preventDefault()
    e.stopPropagation()
    closeMenu(true)
  } else if (e.key === 'Tab') {
    closeMenu(false)
  }
}

function handleOutsidePointerDown(e: PointerEvent) {
  if (!isOpen.value) return
  const target = e.target as Node | null
  if (!target) return
  if (triggerRef.value?.contains(target)) return
  if (listboxRef.value?.contains(target)) return
  closeMenu(false)
}

function handleViewportChange() {
  if (isOpen.value) {
    calculatePosition()
  }
}

watch(
  () => props.disabled,
  (disabled) => {
    if (disabled && isOpen.value) {
      closeMenu(false)
    }
  },
)

onMounted(() => {
  window.addEventListener('pointerdown', handleOutsidePointerDown, true)
  window.addEventListener('resize', handleViewportChange)
  window.addEventListener('scroll', handleViewportChange, true)
})

onUnmounted(() => {
  window.removeEventListener('pointerdown', handleOutsidePointerDown, true)
  window.removeEventListener('resize', handleViewportChange)
  window.removeEventListener('scroll', handleViewportChange, true)
})
</script>

<template>
  <div class="m3e-select relative inline-flex items-center shrink-0">
    <button
      :id="id"
      ref="triggerRef"
      type="button"
      :disabled="disabled"
      aria-haspopup="listbox"
      :aria-expanded="isOpen"
      :aria-controls="listboxId"
      :aria-label="ariaLabel"
      class="m3e-select__trigger relative inline-flex items-center justify-between gap-2 rounded-full pl-3.5 pr-2.5 py-1.5 min-h-9 m3-label-large text-[var(--md-sys-color-on-surface)] cursor-pointer select-none transition-colors duration-[var(--md-sys-motion-duration-effects-fast)] ease-[var(--md-sys-motion-easing-fast-effects)] focus-visible:outline-[3px] focus-visible:outline-[var(--md-sys-color-primary)] focus-visible:outline-offset-2"
      :class="surfaceTone === 'highest'
        ? 'bg-[var(--md-sys-color-surface-container-highest)]'
        : 'bg-[var(--md-sys-color-surface-container-high)]'"
      @click="toggleMenu"
      @keydown="onTriggerKeydown"
    >
      <span class="truncate max-w-[220px]">{{ displayLabel }}</span>
      <M3Icon
        name="arrow_drop_down"
        :size="24"
        class="shrink-0 text-[var(--md-sys-color-on-surface-variant)] transition-transform duration-[var(--md-sys-motion-duration-spatial-fast)] ease-[var(--md-sys-motion-easing-fast-spatial)]"
        :class="isOpen ? 'rotate-180' : ''"
      />
    </button>

    <Teleport to="body">
      <Transition name="m3-menu">
        <div
          v-if="isOpen"
          :id="listboxId"
          ref="listboxRef"
          role="listbox"
          tabindex="-1"
          :aria-label="ariaLabel"
          :aria-activedescendant="activeOptionId"
          class="m3-menu-popover fixed z-[110] overflow-y-auto rounded-[var(--md-sys-shape-corner-medium)] bg-[var(--md-sys-color-surface-container)] p-1.5 shadow-[var(--md-sys-elevation-level2)] outline-none select-none"
          :style="menuStyle"
          @keydown="onListboxKeydown"
        >
          <button
            v-for="(opt, idx) in options"
            :id="optionId(idx)"
            :key="String(opt.value)"
            type="button"
            role="option"
            :disabled="opt.disabled"
            :aria-selected="opt.value === modelValue"
            :data-highlighted="idx === highlightedIndex ? 'true' : undefined"
            class="m3-menu-item flex w-full min-h-12 items-center justify-between gap-2.5 rounded-[var(--md-sys-shape-corner-small)] px-3 py-2 text-left m3-label-large cursor-pointer active:scale-[0.99]"
            :class="[
              opt.value === modelValue
                ? 'bg-[var(--md-sys-color-secondary-container)] text-[var(--md-sys-color-on-secondary-container)]'
                : idx === highlightedIndex
                  ? 'bg-[var(--md-sys-color-surface-container-highest)] text-[var(--md-sys-color-on-surface)]'
                  : 'text-[var(--md-sys-color-on-surface)] hover:bg-[var(--md-sys-color-surface-container-highest)]',
            ]"
            @mouseenter="highlightedIndex = idx"
            @click="selectOption(opt)"
          >
            <span class="truncate">{{ opt.label }}</span>
            <M3Icon
              v-if="opt.value === modelValue"
              name="check"
              :size="24"
              class="shrink-0 text-[var(--md-sys-color-primary)]"
            />
          </button>
        </div>
      </Transition>
    </Teleport>
  </div>
</template>

<style scoped>
.m3e-select__trigger {
  overflow: visible;
}

.m3e-select__trigger::after {
  content: '';
  position: absolute;
  top: 50%;
  left: 50%;
  transform: translate(-50%, -50%);
  min-width: 48px;
  min-height: 48px;
  width: 100%;
  height: 100%;
  background: transparent;
}
</style>
