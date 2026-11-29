<script setup lang="ts">
interface Props {
  connected?: boolean
}

withDefaults(defineProps<Props>(), {
  connected: false,
})
</script>

<template>
  <div
    class="m3e-button-group inline-flex items-center select-none"
    :class="connected ? 'm3e-button-group--connected' : 'gap-3'"
    role="group"
  >
    <slot />
  </div>
</template>

<style scoped>
.m3e-button-group {
  box-sizing: border-box;
}

.m3e-button-group :deep(.m3e-btn) {
  flex: 1 1 auto;
  transition:
    flex-grow var(--md-sys-motion-spatial-fast),
    padding-inline var(--md-sys-motion-spatial-fast),
    border-radius var(--md-sys-motion-spatial-fast),
    transform var(--md-sys-motion-spatial-fast),
    background-color var(--md-sys-motion-effects-fast),
    border-color var(--md-sys-motion-effects-fast),
    color var(--md-sys-motion-effects-fast),
    box-shadow var(--md-sys-motion-effects-fast);
}

/* Neighbor flex on hover/press */
.m3e-button-group :deep(.m3e-btn:hover:not(:disabled)) {
  flex-grow: 1.08;
}

.m3e-button-group :deep(.m3e-btn:active:not(:disabled)),
.m3e-button-group :deep(.m3e-btn--pressed:not(:disabled)) {
  flex-grow: 1.15;
}

/* True M3E connected button group: 2px gap, no clipping outer border */
.m3e-button-group--connected {
  gap: 2px;
}

.m3e-button-group--connected :deep(.m3e-btn) {
  border-radius: var(--md-sys-shape-corner-small, 8px);
}

.m3e-button-group--connected :deep(.m3e-btn.m3e-btn--text:not(.m3e-btn--selected)) {
  background-color: var(--md-sys-color-surface-container-high);
  color: var(--md-sys-color-on-surface-variant);
}

.m3e-button-group--connected :deep(.m3e-btn:first-child) {
  border-top-left-radius: var(--md-sys-shape-corner-full, 9999px);
  border-bottom-left-radius: var(--md-sys-shape-corner-full, 9999px);
}

.m3e-button-group--connected :deep(.m3e-btn:last-child) {
  border-top-right-radius: var(--md-sys-shape-corner-full, 9999px);
  border-bottom-right-radius: var(--md-sys-shape-corner-full, 9999px);
}

/* Selected button morphs to full pill */
.m3e-button-group--connected :deep(.m3e-btn.m3e-btn--selected),
.m3e-button-group--connected :deep(.m3e-btn[aria-pressed="true"]),
.m3e-button-group--connected :deep(.m3e-btn[aria-selected="true"]) {
  border-radius: var(--md-sys-shape-corner-full, 9999px);
}

/* Pressed button in connected group morphs inner corners slightly squarer while expanding */
.m3e-button-group--connected :deep(.m3e-btn:active:not(:disabled)),
.m3e-button-group--connected :deep(.m3e-btn--pressed:not(:disabled)) {
  border-radius: var(--md-sys-shape-corner-small, 8px);
}

@media (prefers-reduced-motion: reduce) {
  .m3e-button-group :deep(.m3e-btn) {
    transition:
      background-color var(--md-sys-motion-effects-fast),
      border-color var(--md-sys-motion-effects-fast),
      color var(--md-sys-motion-effects-fast) !important;
  }
  .m3e-button-group :deep(.m3e-btn:hover:not(:disabled)),
  .m3e-button-group :deep(.m3e-btn:active:not(:disabled)),
  .m3e-button-group :deep(.m3e-btn--pressed:not(:disabled)) {
    flex-grow: 1;
  }
}
</style>
