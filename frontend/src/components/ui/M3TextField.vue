<script setup lang="ts">
import { computed, nextTick, onMounted, ref, watch } from 'vue'
import M3Icon from './M3Icon.vue'

interface Props {
  modelValue?: string | number
  label?: string
  labelBg?: string
  placeholder?: string
  type?: string
  variant?: 'outlined' | 'filled'
  leadingIcon?: string
  trailingIcon?: string
  trailingIconLabel?: string
  supportingText?: string
  errorText?: string
  error?: boolean
  disabled?: boolean
  readonly?: boolean
  required?: boolean
  maxlength?: number
  id?: string
  name?: string
  autofocus?: boolean
  autocomplete?: string
  spellcheck?: boolean
}

const props = withDefaults(defineProps<Props>(), {
  modelValue: '',
  label: '',
  labelBg: undefined,
  placeholder: '',
  type: 'text',
  variant: 'outlined',
  leadingIcon: undefined,
  trailingIcon: undefined,
  trailingIconLabel: undefined,
  supportingText: undefined,
  errorText: undefined,
  error: false,
  disabled: false,
  readonly: false,
  required: false,
  maxlength: undefined,
  id: undefined,
  name: undefined,
  autofocus: false,
  autocomplete: 'off',
  spellcheck: false,
})

const emit = defineEmits<{
  (e: 'update:modelValue', value: string): void
  (e: 'input', value: string): void
  (e: 'change', value: string): void
  (e: 'trailingIconClick'): void
  (e: 'keydown', event: KeyboardEvent): void
}>()

const uid = Math.random().toString(36).slice(2, 9)
const supportingId = computed(() => `${props.id || `m3-field-${uid}`}-supporting`)

const inputRef = ref<HTMLInputElement | null>(null)
const isFocused = ref(false)

const hasValue = computed(() => {
  return props.modelValue !== undefined && props.modelValue !== null && String(props.modelValue).length > 0
})

const isFloating = computed(() => {
  return isFocused.value || hasValue.value
})

const effectiveError = computed(() => {
  return props.error || !!props.errorText
})

function onFocus() {
  if (props.disabled || props.readonly) return
  isFocused.value = true
}

function onBlur() {
  isFocused.value = false
}

function onInput(e: Event) {
  const val = (e.target as HTMLInputElement).value
  emit('update:modelValue', val)
  emit('input', val)
}

function onChange(e: Event) {
  const val = (e.target as HTMLInputElement).value
  emit('update:modelValue', val)
  emit('change', val)
}

function onKeyDown(e: KeyboardEvent) {
  emit('keydown', e)
}

function onTrailingClick() {
  if (props.disabled) return
  emit('trailingIconClick')
}

onMounted(async () => {
  if (props.autofocus) {
    await nextTick()
    inputRef.value?.focus()
  }
})

watch(
  () => props.autofocus,
  (val) => {
    if (val) {
      inputRef.value?.focus()
    }
  }
)

defineExpose({
  focus: () => {
    inputRef.value?.focus()
  },
})
</script>

<template>
  <div
    class="m3-text-field-wrapper flex flex-col w-full text-left select-none"
    :style="labelBg ? { '--m3-field-bg': labelBg } : undefined"
  >
    <!-- M3 Outlined / Filled Container (56dp height) -->
    <div
      class="m3e-text-field__container relative flex items-center h-14 w-full cursor-text"
      :class="[
        variant === 'filled'
          ? [
            'm3e-text-field__container--filled rounded-t-[var(--md-sys-shape-corner-extra-small)] rounded-b-none bg-[var(--md-sys-color-surface-container-highest)] border-0 border-b',
            effectiveError
              ? 'border-[var(--md-sys-color-error)] shadow-[inset_0_-1px_0_0_var(--md-sys-color-error)]'
              : isFocused
                ? 'border-[var(--md-sys-color-primary)] shadow-[inset_0_-1px_0_0_var(--md-sys-color-primary)]'
                : 'border-[var(--md-sys-color-outline-variant)] hover:border-[var(--md-sys-color-on-surface)]',
          ]
          : [
            'rounded-[var(--md-sys-shape-corner-extra-small)] bg-transparent border',
            effectiveError
              ? 'border-[var(--md-sys-color-error)] shadow-[inset_0_0_0_1px_var(--md-sys-color-error)]'
              : isFocused
                ? 'border-[var(--md-sys-color-primary)] shadow-[inset_0_0_0_1px_var(--md-sys-color-primary)]'
                : 'border-[var(--md-sys-color-outline-variant)] hover:border-[var(--md-sys-color-on-surface)]',
          ],
        disabled && 'opacity-38 pointer-events-none',
      ]"
      @click="inputRef?.focus()"
    >
      <!-- Leading Icon (24dp) -->
      <div
        v-if="leadingIcon"
        class="m3e-text-field__icon absolute left-3.5 flex items-center justify-center size-6 pointer-events-none"
        :class="effectiveError
          ? 'text-[var(--md-sys-color-error)]'
          : isFocused
            ? 'text-[var(--md-sys-color-primary)]'
            : 'text-[var(--md-sys-color-on-surface-variant)]'"
      >
        <M3Icon
          :name="leadingIcon"
          :size="24"
        />
      </div>

      <!-- Floating Label -->
      <label
        v-if="label"
        :for="id"
        class="m3e-text-field__label absolute pointer-events-none select-none truncate max-w-[calc(100%-32px)]"
        :style="variant !== 'filled' && isFloating && labelBg ? { backgroundColor: labelBg } : undefined"
        :class="[
          variant === 'filled'
            ? isFloating
              ? [
                'top-1.5 px-0 m3-label-small bg-transparent z-10',
                leadingIcon ? 'left-12' : 'left-4',
              ]
              : leadingIcon
                ? 'left-12 top-4 m3-body-large'
                : 'left-4 top-4 m3-body-large'
            : isFloating
              ? '-top-2.5 left-3 px-1 m3-label-small rounded-[var(--md-sys-shape-corner-extra-small)] bg-[var(--m3-field-bg,var(--md-sys-color-surface-container-high))] z-10'
              : leadingIcon
                ? 'left-12 top-4 m3-body-large'
                : 'left-4 top-4 m3-body-large',
          effectiveError
            ? 'text-[var(--md-sys-color-error)]'
            : isFocused
              ? 'text-[var(--md-sys-color-primary)]'
              : 'text-[var(--md-sys-color-on-surface-variant)]',
        ]"
      >
        {{ label }}
      </label>

      <!-- Native Input -->
      <input
        :id="id"
        ref="inputRef"
        :value="modelValue"
        :type="type"
        :placeholder="isFloating || !label ? placeholder : ''"
        :disabled="disabled"
        :readonly="readonly"
        :required="required"
        :maxlength="maxlength"
        :name="name"
        :autocomplete="autocomplete"
        :spellcheck="spellcheck"
        :aria-invalid="effectiveError ? 'true' : undefined"
        :aria-describedby="(errorText || supportingText) ? supportingId : undefined"
        class="w-full h-full bg-transparent m3-body-large text-[var(--md-sys-color-on-surface)] placeholder:text-[var(--md-sys-color-on-surface-variant)] outline-none border-0"
        :class="[
          leadingIcon ? 'pl-12' : 'pl-4',
          trailingIcon ? 'pr-13' : 'pr-4',
          variant === 'filled' && label && 'pt-4',
        ]"
        @focus="onFocus"
        @blur="onBlur"
        @input="onInput"
        @change="onChange"
        @keydown="onKeyDown"
      >

      <!-- Trailing Icon / Action (48x48 touch target with M3 state layer) -->
      <button
        v-if="trailingIcon"
        type="button"
        :disabled="disabled"
        :aria-label="trailingIconLabel"
        class="m3e-text-field__icon m3e-text-field__trailing absolute right-1 flex items-center justify-center size-12 rounded-full cursor-pointer"
        :class="effectiveError
          ? 'text-[var(--md-sys-color-error)]'
          : isFocused
            ? 'text-[var(--md-sys-color-primary)]'
            : 'text-[var(--md-sys-color-on-surface-variant)] hover:text-[var(--md-sys-color-on-surface)]'"
        @click.stop="onTrailingClick"
      >
        <M3Icon
          :name="trailingIcon"
          :size="24"
        />
      </button>
    </div>

    <!-- Supporting or Error Text -->
    <div
      v-if="errorText || supportingText"
      :id="supportingId"
      class="flex items-start justify-between gap-2 px-3.5 pt-1 m3-body-small leading-tight"
      :class="effectiveError ? 'text-[var(--md-sys-color-error)]' : 'text-[var(--md-sys-color-on-surface-variant)]'"
    >
      <span class="min-w-0 break-words">{{ errorText || supportingText }}</span>
      <span
        v-if="maxlength"
        class="ml-2 shrink-0 text-[var(--md-sys-color-on-surface-variant)]"
      >
        {{ String(modelValue || '').length }}/{{ maxlength }}
      </span>
    </div>
  </div>
</template>

<style scoped>
.m3e-text-field__container {
  transition:
    border-color var(--md-sys-motion-effects-fast),
    background-color var(--md-sys-motion-effects-fast),
    box-shadow var(--md-sys-motion-effects-fast);
}

.m3e-text-field__icon {
  transition: color var(--md-sys-motion-effects-fast);
}

.m3e-text-field__label {
  transition:
    top var(--md-sys-motion-spatial-fast),
    left var(--md-sys-motion-spatial-fast),
    font-size var(--md-sys-motion-effects-fast),
    line-height var(--md-sys-motion-effects-fast),
    padding var(--md-sys-motion-spatial-fast),
    transform var(--md-sys-motion-spatial-fast),
    color var(--md-sys-motion-effects-fast),
    background-color var(--md-sys-motion-effects-fast);
}

@media (prefers-reduced-motion: reduce) {
  .m3e-text-field__label {
    transition:
      color var(--md-sys-motion-effects-fast),
      background-color var(--md-sys-motion-effects-fast);
  }
}

input:-webkit-autofill,
input:-webkit-autofill:hover,
input:-webkit-autofill:focus {
  -webkit-text-fill-color: var(--md-sys-color-on-surface);
  transition: background-color 5000s ease-in-out 0s;
}
</style>
