<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch } from 'vue'
import M3Icon from './M3Icon.vue'
import M3IconButton from './M3IconButton.vue'

export interface M3SearchSuggestion {
  label: string
  icon?: string
  supportingText?: string
}

interface Props {
  modelValue?: string
  placeholder?: string
  dense?: boolean
  disabled?: boolean
  suggestions?: Array<string | M3SearchSuggestion>
  fullScreen?: boolean
  contained?: boolean
  dropdownGapSize?: number
  ariaLabel?: string
  clearLabel?: string
  id?: string
  autofocus?: boolean
}

const props = withDefaults(defineProps<Props>(), {
  modelValue: '',
  placeholder: 'Search',
  dense: false,
  disabled: false,
  suggestions: undefined,
  fullScreen: false,
  contained: false,
  dropdownGapSize: undefined,
  ariaLabel: undefined,
  clearLabel: 'Clear search',
  id: undefined,
  autofocus: false,
})

const emit = defineEmits<{
  (e: 'update:modelValue', value: string): void
  (e: 'input', value: string): void
  (e: 'search', value: string): void
  (e: 'clear'): void
  (e: 'expandedChange', expanded: boolean): void
}>()

const searchBarRef = ref<HTMLElement | null>(null)
const fallbackInputRef = ref<HTMLInputElement | null>(null)

const hasNativeCustomElement = computed(() => {
  return typeof customElements !== 'undefined' && Boolean(customElements.get('md-search-bar'))
})

const hasValue = computed(() => String(props.modelValue ?? '').length > 0)

const normalizedSuggestions = computed<M3SearchSuggestion[]>(() => {
  if (!props.suggestions || props.suggestions.length === 0) return []
  return props.suggestions.map((item) => (typeof item === 'string' ? { label: item } : item))
})

const suggestionsAttr = computed(() => {
  if (normalizedSuggestions.value.length === 0) return undefined
  return JSON.stringify(normalizedSuggestions.value)
})

function syncNativeProperties() {
  const el = searchBarRef.value as (HTMLElement & {
    value?: string
    suggestions?: M3SearchSuggestion[]
  }) | null
  if (!el) return
  if (el.value !== props.modelValue) {
    el.value = props.modelValue
  }
  if (props.suggestions) {
    el.suggestions = normalizedSuggestions.value
  }
}

function onNativeInput(e: Event) {
  if (props.disabled) return
  const customEvent = e as CustomEvent<{ value?: string }>
  const val = customEvent.detail?.value ?? (e.target as HTMLInputElement & { value?: string })?.value ?? ''
  emit('update:modelValue', val)
  emit('input', val)
}

function onNativeSearch(e: Event) {
  if (props.disabled) return
  const customEvent = e as CustomEvent<{ value?: string }>
  const val = customEvent.detail?.value ?? props.modelValue
  if (val !== props.modelValue) {
    emit('update:modelValue', val)
  }
  emit('search', val)
}

function onNativeClear() {
  if (props.disabled) return
  emit('update:modelValue', '')
  emit('input', '')
  emit('clear')
}

function onNativeExpandedChange(e: Event) {
  const customEvent = e as CustomEvent<{ expanded?: boolean }>
  emit('expandedChange', Boolean(customEvent.detail?.expanded))
}

function onClearClick() {
  if (props.disabled) return
  const el = searchBarRef.value as (HTMLElement & { value?: string; focus?: () => void }) | null
  if (el) {
    el.value = ''
  }
  if (fallbackInputRef.value) {
    fallbackInputRef.value.value = ''
  }
  emit('update:modelValue', '')
  emit('input', '')
  emit('clear')
  nextTick(() => {
    focus()
  })
}

function onFallbackInput(e: Event) {
  if (props.disabled) return
  const val = (e.target as HTMLInputElement).value
  emit('update:modelValue', val)
  emit('input', val)
}

function onFallbackSearch() {
  if (props.disabled) return
  emit('search', props.modelValue)
}

function onFallbackEscape() {
  if (props.disabled) return
  if (hasValue.value) {
    onClearClick()
  }
}

function focus(options?: Parameters<HTMLElement['focus']>[0]) {
  if (hasNativeCustomElement.value) {
    searchBarRef.value?.focus(options)
  } else {
    fallbackInputRef.value?.focus(options)
  }
}

watch(
  () => [props.modelValue, props.suggestions],
  () => {
    syncNativeProperties()
  },
)

onMounted(async () => {
  syncNativeProperties()
  if (props.autofocus) {
    await nextTick()
    focus()
  }
})

defineExpose({
  focus,
  clear: onClearClick,
})
</script>

<template>
  <md-search-bar
    :id="hasNativeCustomElement ? id : undefined"
    ref="searchBarRef"
    class="m3e-search-bar w-full select-none"
    :class="[dense && 'is-dense', disabled && 'is-disabled']"
    :value="modelValue"
    :placeholder="placeholder"
    :disabled="disabled || undefined"
    :suggestions="suggestionsAttr"
    :full-screen="fullScreen || undefined"
    :contained="contained || undefined"
    :dropdown-gap-size="dropdownGapSize !== undefined ? dropdownGapSize : undefined"
    :aria-label="ariaLabel || placeholder"
    @input="onNativeInput"
    @search="onNativeSearch"
    @clear="onNativeClear"
    @expanded-change="onNativeExpandedChange"
  >
    <M3IconButton
      v-if="hasNativeCustomElement && hasValue && !disabled"
      slot="trailing"
      icon="close"
      :size="dense ? 'xs' : 's'"
      :aria-label="clearLabel"
      @click.stop="onClearClick"
    />

    <!-- Fallback inline pill rendered only when md-search-bar custom element is not registered (e.g. jsdom unit tests) -->
    <div
      v-if="!hasNativeCustomElement"
      class="m3e-search-bar__fallback flex w-full items-center gap-1 rounded-[var(--md-sys-shape-corner-full)] bg-[var(--md-sys-color-surface-container-high)] px-1 text-[var(--md-sys-color-on-surface)]"
      :class="[dense ? 'h-12' : 'h-14', disabled && 'opacity-38 pointer-events-none']"
      role="search"
    >
      <span
        class="inline-flex size-12 shrink-0 items-center justify-center text-[var(--md-sys-color-on-surface)]"
        aria-hidden="true"
      >
        <M3Icon
          name="search"
          :size="24"
        />
      </span>
      <input
        :id="id"
        ref="fallbackInputRef"
        type="search"
        :value="modelValue"
        :placeholder="placeholder"
        :disabled="disabled"
        :aria-label="ariaLabel || placeholder"
        autocomplete="off"
        spellcheck="false"
        class="m3e-search-bar__input min-w-0 flex-1 bg-transparent m3-body-large text-[var(--md-sys-color-on-surface)] placeholder:text-[var(--md-sys-color-on-surface-variant)] outline-none border-0"
        :class="!hasValue && 'pr-4'"
        @input.stop="onFallbackInput"
        @keydown.enter="onFallbackSearch"
        @keydown.escape="onFallbackEscape"
      >
      <M3IconButton
        v-if="hasValue && !disabled"
        icon="close"
        :size="dense ? 'xs' : 's'"
        :aria-label="clearLabel"
        @click.stop="onClearClick"
      />
    </div>
  </md-search-bar>
</template>

<style scoped>
md-search-bar.m3e-search-bar {
  display: block;
  width: 100%;
  height: 56px;
  border-radius: var(--md-sys-shape-corner-full);
  --md-search-bar-container-color: var(--m3-search-bar-bg, var(--md-sys-color-surface-container-high));
}

md-search-bar.m3e-search-bar.is-dense {
  height: 48px;
}

md-search-bar.m3e-search-bar::part(container) {
  border-radius: var(--md-sys-shape-corner-full);
  background-color: var(--m3-search-bar-bg, var(--md-sys-color-surface-container-high));
}

md-search-bar.m3e-search-bar.is-dense::part(container),
md-search-bar.m3e-search-bar.is-dense::part(input-field) {
  height: 48px;
}

.m3e-search-bar__input::-webkit-search-decoration,
.m3e-search-bar__input::-webkit-search-cancel-button,
.m3e-search-bar__input::-webkit-search-results-button,
.m3e-search-bar__input::-webkit-search-results-decoration {
  -webkit-appearance: none;
  appearance: none;
  display: none;
}
</style>
