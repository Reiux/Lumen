<script setup lang="ts">
import { computed, ref } from 'vue'
import M3Icon from './M3Icon.vue'
import M3LoadingIndicator from './M3LoadingIndicator.vue'

interface Props {
  variant?: 'filled' | 'elevated' | 'tonal' | 'outlined' | 'text'
  size?: 'xs' | 's' | 'm' | 'l' | 'xl'
  shape?: 'round' | 'square'
  color?: 'primary' | 'error' | 'secondary'
  destructive?: boolean
  selected?: boolean
  toggle?: boolean
  icon?: string
  trailingIcon?: string
  disabled?: boolean
  loading?: boolean
  type?: 'button' | 'submit' | 'reset'
  ariaLabel?: string
  title?: string
  fullWidth?: boolean
}

const props = withDefaults(defineProps<Props>(), {
  variant: undefined,
  size: 's',
  shape: 'round',
  color: 'primary',
  destructive: false,
  selected: undefined,
  toggle: false,
  icon: undefined,
  trailingIcon: undefined,
  disabled: false,
  loading: false,
  type: 'button',
  ariaLabel: undefined,
  title: undefined,
  fullWidth: false,
})

const emit = defineEmits<{
  (e: 'click', event: MouseEvent): void
}>()

const isPressed = ref(false)

const isSelected = computed(() => {
  if (props.selected !== undefined) return props.selected
  return false
})

const effectiveVariant = computed(() => {
  if (props.toggle && isSelected.value) {
    return props.variant === 'filled' ? 'filled' : 'tonal'
  }
  return props.variant ?? 'filled'
})

const iconSize = computed(() => {
  switch (props.size) {
    case 'xs':
    case 's':
      return 20
    case 'm':
      return 24
    case 'l':
      return 32
    case 'xl':
      return 40
    default:
      return 20
  }
})

let pressTimeout: ReturnType<typeof setTimeout> | null = null

function onClick(e: MouseEvent) {
  if (props.disabled || props.loading) {
    e.stopPropagation()
    e.preventDefault()
    return
  }
  emit('click', e)
}

function onPointerDown() {
  if (props.disabled || props.loading) return
  if (pressTimeout) {
    clearTimeout(pressTimeout)
    pressTimeout = null
  }
  isPressed.value = true
}

function onPointerUp() {
  if (pressTimeout) clearTimeout(pressTimeout)
  pressTimeout = setTimeout(() => {
    isPressed.value = false
    pressTimeout = null
  }, 150)
}

function onPointerLeave() {
  if (pressTimeout) {
    clearTimeout(pressTimeout)
    pressTimeout = null
  }
  isPressed.value = false
}
</script>

<template>
  <button
    :type="type"
    :disabled="disabled || loading"
    :aria-label="ariaLabel"
    :aria-pressed="toggle ? isSelected : undefined"
    :title="title"
    class="m3e-btn no-state-layer select-none cursor-pointer"
    :class="[
      `m3e-btn--${effectiveVariant}`,
      `m3e-btn--${size}`,
      shape === 'square' && 'm3e-btn--square',
      (destructive || color === 'error') && 'm3e-btn--destructive',
      color === 'secondary' && 'm3e-btn--secondary',
      toggle && 'm3e-btn--toggle',
      isSelected && 'm3e-btn--selected',
      isPressed && 'm3e-btn--pressed',
      loading && 'is-loading',
      fullWidth && 'w-full',
      disabled && 'is-disabled',
    ]"
    @click="onClick"
    @pointerdown="onPointerDown"
    @pointerup="onPointerUp"
    @pointerleave="onPointerLeave"
    @pointercancel="onPointerLeave"
  >
    <!-- State Layer overlay -->
    <span
      class="m3e-state-layer"
      aria-hidden="true"
    />

    <!-- Leading Icon / Spinner -->
    <span
      v-if="loading || icon || $slots.icon"
      class="m3e-btn__icon leading-none flex items-center justify-center shrink-0"
    >
      <slot name="icon">
        <M3LoadingIndicator
          v-if="loading"
          size="xs"
        />
        <M3Icon
          v-else-if="icon"
          :name="icon"
          :size="iconSize"
        />
      </slot>
    </span>

    <!-- Label -->
    <span
      v-if="$slots.default"
      class="m3e-btn__label truncate"
    >
      <slot />
    </span>

    <!-- Trailing Icon -->
    <span
      v-if="trailingIcon || $slots.trailingIcon"
      class="m3e-btn__trailing-icon leading-none flex items-center justify-center shrink-0"
    >
      <slot name="trailingIcon">
        <M3Icon
          :name="trailingIcon!"
          :size="iconSize"
        />
      </slot>
    </span>
  </button>
</template>

<style scoped>
.m3e-btn {
  position: relative;
  display: inline-flex;
  align-items: center;
  justify-content: center;
  vertical-align: middle;
  white-space: nowrap;
  flex-shrink: 0;
  gap: 8px;
  /* Exact half-height pill radius prevents overshooting spatial springs from underflowing border-radius to 0px */
  --m3e-btn-round-radius: 20px;
  --m3e-btn-square-radius: var(--md-sys-shape-corner-medium, 12px);
  --m3e-btn-pressed-radius: var(--md-sys-shape-corner-small, 8px);
  --m3e-btn-pad-x: 16px;
  border-radius: var(--m3e-btn-round-radius);
  border: 1px solid transparent;
  outline: none;
  font-family: inherit;
  font-size: var(--m3-type-label-large-size);
  line-height: var(--m3-type-label-large-line-height);
  font-weight: var(--m3-type-label-large-weight);
  letter-spacing: var(--m3-type-label-large-letter-spacing);
  font-variation-settings: 'ROND' 85, 'GRAD' 0;
  font-optical-sizing: auto;
  overflow: visible;
  box-sizing: border-box;
  text-decoration: none;
  -webkit-tap-highlight-color: transparent;
  transition:
    border-radius var(--md-sys-motion-spatial-fast),
    transform var(--md-sys-motion-spatial-fast),
    font-variation-settings var(--md-sys-motion-effects-fast),
    background-color var(--md-sys-motion-effects-fast),
    border-color var(--md-sys-motion-effects-fast),
    color var(--md-sys-motion-effects-fast),
    box-shadow var(--md-sys-motion-effects-fast);
}

.m3e-btn:hover:not(:disabled),
.m3e-btn--selected {
  font-variation-settings: 'ROND' 85, 'GRAD' 60;
}

/* Square shape & toggle selected shape: per-size M3E square corner (and reverse for square toggles) */
.m3e-btn--square,
.m3e-btn--toggle.m3e-btn--selected {
  border-radius: var(--m3e-btn-square-radius);
}

.m3e-btn--square.m3e-btn--toggle.m3e-btn--selected {
  border-radius: var(--m3e-btn-round-radius);
}

.m3e-btn--toggle.m3e-btn--selected:not(.m3e-btn--filled) {
  background-color: var(--md-sys-color-secondary-container);
  color: var(--md-sys-color-on-secondary-container);
}

/* Morph on press: per-size M3E pressed corner and subtle recoil */
.m3e-btn:active:not(:disabled),
.m3e-btn.m3e-btn--pressed:not(:disabled) {
  border-radius: var(--m3e-btn-pressed-radius);
  transform: scale(0.97);
}

/* M3E Size Scale: XS (32), S (40), M (56), L (96), XL (136) */
.m3e-btn--xs {
  height: 32px;
  --m3e-btn-pad-x: 12px;
  padding: 0 var(--m3e-btn-pad-x);
  font-size: var(--m3-type-label-small-size);
  line-height: var(--m3-type-label-small-line-height);
  font-weight: var(--m3-type-label-small-weight);
  gap: 8px;
  --m3e-btn-round-radius: 16px;
  --m3e-btn-square-radius: var(--md-sys-shape-corner-medium, 12px);
  --m3e-btn-pressed-radius: var(--md-sys-shape-corner-small, 8px);
}

.m3e-btn--s {
  height: 40px;
  --m3e-btn-pad-x: 16px;
  padding: 0 var(--m3e-btn-pad-x);
  font-size: var(--m3-type-label-large-size);
  line-height: var(--m3-type-label-large-line-height);
  font-weight: var(--m3-type-label-large-weight);
  letter-spacing: var(--m3-type-label-large-letter-spacing);
  gap: 8px;
  --m3e-btn-round-radius: 20px;
  --m3e-btn-square-radius: var(--md-sys-shape-corner-medium, 12px);
  --m3e-btn-pressed-radius: var(--md-sys-shape-corner-small, 8px);
}

/* Ensure >= 48x48 hit target for XS (32px) and S (40px) buttons */
.m3e-btn--xs::after,
.m3e-btn--s::after {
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

.m3e-btn--m {
  height: 56px;
  --m3e-btn-pad-x: 24px;
  padding: 0 var(--m3e-btn-pad-x);
  font-size: var(--m3-type-label-large-size);
  line-height: var(--m3-type-label-large-line-height);
  font-weight: var(--m3-type-label-large-weight);
  letter-spacing: var(--m3-type-label-large-letter-spacing);
  gap: 8px;
  --m3e-btn-round-radius: 28px;
  --m3e-btn-square-radius: var(--md-sys-shape-corner-large, 16px);
  --m3e-btn-pressed-radius: var(--md-sys-shape-corner-medium, 12px);
}

.m3e-btn--l {
  height: 96px;
  --m3e-btn-pad-x: 48px;
  padding: 0 var(--m3e-btn-pad-x);
  font-size: var(--m3-type-title-medium-size);
  line-height: var(--m3-type-title-medium-line-height);
  font-weight: var(--m3-type-title-medium-weight);
  gap: 12px;
  --m3e-btn-round-radius: 48px;
  --m3e-btn-square-radius: var(--md-sys-shape-corner-extra-large, 28px);
  --m3e-btn-pressed-radius: var(--md-sys-shape-corner-large, 16px);
}

.m3e-btn--xl {
  height: 136px;
  --m3e-btn-pad-x: 64px;
  padding: 0 var(--m3e-btn-pad-x);
  font-size: var(--m3-type-headline-small-size);
  line-height: var(--m3-type-headline-small-line-height);
  font-weight: var(--m3-type-headline-small-weight);
  gap: 16px;
  --m3e-btn-round-radius: 68px;
  --m3e-btn-square-radius: var(--md-sys-shape-corner-extra-large, 28px);
  --m3e-btn-pressed-radius: var(--md-sys-shape-corner-large, 16px);
}

/* Slotted SVG icon sizing per M3E size token */
.m3e-btn--xs .m3e-btn__icon :deep(svg),
.m3e-btn--xs .m3e-btn__trailing-icon :deep(svg),
.m3e-btn--s .m3e-btn__icon :deep(svg),
.m3e-btn--s .m3e-btn__trailing-icon :deep(svg) {
  width: 20px;
  height: 20px;
}

.m3e-btn--m .m3e-btn__icon :deep(svg),
.m3e-btn--m .m3e-btn__trailing-icon :deep(svg) {
  width: 24px;
  height: 24px;
}

.m3e-btn--l .m3e-btn__icon :deep(svg),
.m3e-btn--l .m3e-btn__trailing-icon :deep(svg) {
  width: 32px;
  height: 32px;
}

.m3e-btn--xl .m3e-btn__icon :deep(svg),
.m3e-btn--xl .m3e-btn__trailing-icon :deep(svg) {
  width: 40px;
  height: 40px;
}

/* State layers: hover 8%, focus 10%, pressed 10% overlay of content color */
.m3e-state-layer {
  position: absolute;
  inset: 0;
  border-radius: inherit;
  background-color: currentColor;
  opacity: 0;
  pointer-events: none;
  transition: opacity var(--md-sys-motion-effects-fast);
}

.m3e-btn:hover:not(:disabled) > .m3e-state-layer {
  opacity: 0.08;
}

.m3e-btn:focus-visible > .m3e-state-layer {
  opacity: 0.10;
}

.m3e-btn:active:not(:disabled) > .m3e-state-layer,
.m3e-btn--pressed:not(:disabled) > .m3e-state-layer {
  opacity: 0.10;
}

/* Keyboard focus ring (3px, primary) */
.m3e-btn:focus-visible {
  outline: 3px solid var(--md-sys-color-primary);
  outline-offset: 2px;
}

/* Variants */
.m3e-btn--filled {
  background-color: var(--md-sys-color-primary);
  color: var(--md-sys-color-on-primary);
  border-color: transparent;
  box-shadow: var(--md-sys-elevation-level0);
}

.m3e-btn--tonal {
  background-color: var(--md-sys-color-secondary-container);
  color: var(--md-sys-color-on-secondary-container);
  border-color: transparent;
}

.m3e-btn--elevated {
  background-color: var(--md-sys-color-surface-container-low);
  color: var(--md-sys-color-primary);
  border-color: transparent;
  box-shadow: var(--md-sys-elevation-level1);
}

.m3e-btn--elevated:hover:not(:disabled) {
  box-shadow: var(--md-sys-elevation-level2);
}

.m3e-btn--outlined {
  background-color: transparent;
  color: var(--md-sys-color-primary);
  border-color: var(--md-sys-color-outline);
}

.m3e-btn--l.m3e-btn--outlined {
  border-width: 2px;
}

.m3e-btn--xl.m3e-btn--outlined {
  border-width: 3px;
}

.m3e-btn--text {
  background-color: transparent;
  color: var(--md-sys-color-primary);
  border-color: transparent;
  --m3e-btn-pad-x: 12px;
  padding-left: var(--m3e-btn-pad-x);
  padding-right: var(--m3e-btn-pad-x);
}

/* Secondary color variants */
.m3e-btn--secondary.m3e-btn--filled {
  background-color: var(--md-sys-color-secondary);
  color: var(--md-sys-color-on-secondary);
}

.m3e-btn--secondary.m3e-btn--tonal {
  background-color: var(--md-sys-color-secondary-container);
  color: var(--md-sys-color-on-secondary-container);
}

.m3e-btn--secondary.m3e-btn--outlined {
  border-color: var(--md-sys-color-secondary);
  color: var(--md-sys-color-secondary);
}

.m3e-btn--secondary.m3e-btn--text {
  color: var(--md-sys-color-secondary);
}

/* Destructive / Error variants */
.m3e-btn--destructive.m3e-btn--filled {
  background-color: var(--md-sys-color-error);
  color: var(--md-sys-color-on-error);
}

.m3e-btn--destructive.m3e-btn--tonal {
  background-color: var(--md-sys-color-error-container);
  color: var(--md-sys-color-on-error-container);
}

.m3e-btn--destructive.m3e-btn--outlined {
  border-color: var(--md-sys-color-error);
  color: var(--md-sys-color-error);
}

.m3e-btn--destructive.m3e-btn--text {
  color: var(--md-sys-color-error);
}

/* Disabled = 38% content, 12% container */
.m3e-btn:disabled,
.m3e-btn.is-disabled {
  cursor: not-allowed;
  pointer-events: none;
  box-shadow: none !important;
}

.m3e-btn--filled:disabled,
.m3e-btn--tonal:disabled,
.m3e-btn--elevated:disabled {
  background-color: color-mix(in srgb, var(--md-sys-color-on-surface) 12%, transparent);
  color: color-mix(in srgb, var(--md-sys-color-on-surface) 38%, transparent);
  border-color: transparent;
}

.m3e-btn--outlined:disabled {
  background-color: transparent;
  border-color: color-mix(in srgb, var(--md-sys-color-on-surface) 12%, transparent);
  color: color-mix(in srgb, var(--md-sys-color-on-surface) 38%, transparent);
}

.m3e-btn--text:disabled {
  background-color: transparent;
  border-color: transparent;
  color: color-mix(in srgb, var(--md-sys-color-on-surface) 38%, transparent);
}

/* Loading */
.m3e-btn.is-loading {
  pointer-events: none;
  opacity: 0.85;
}

/* Reduced motion preference: no morph, preserve resting shape on press */
@media (prefers-reduced-motion: reduce) {
  .m3e-btn {
    --m3e-btn-pressed-radius: var(--m3e-btn-round-radius);
    transition:
      background-color var(--md-sys-motion-effects-fast),
      border-color var(--md-sys-motion-effects-fast),
      color var(--md-sys-motion-effects-fast) !important;
  }
  .m3e-btn--square,
  .m3e-btn--toggle.m3e-btn--selected {
    --m3e-btn-pressed-radius: var(--m3e-btn-square-radius);
  }
  .m3e-btn--square.m3e-btn--toggle.m3e-btn--selected {
    --m3e-btn-pressed-radius: var(--m3e-btn-round-radius);
  }
  .m3e-btn:active:not(:disabled),
  .m3e-btn--pressed:not(:disabled) {
    transform: none !important;
  }
}
</style>
