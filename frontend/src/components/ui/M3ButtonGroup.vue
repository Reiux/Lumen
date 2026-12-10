<script setup lang="ts">
import { nextTick, onMounted, onUnmounted, onUpdated, ref } from 'vue'

interface Props {
  connected?: boolean
}

withDefaults(defineProps<Props>(), {
  connected: false,
})

const groupRef = ref<HTMLElement | null>(null)
const isWrapped = ref(false)
let resizeObserver: ResizeObserver | null = null
let mutationObserver: MutationObserver | null = null
let rafId: number | null = null

function updateRowMarkers() {
  const container = groupRef.value
  if (!container) return

  const buttons = Array.from(container.querySelectorAll<HTMLElement>(':scope > .m3e-btn')).filter((el) => {
    const style = window.getComputedStyle(el)
    return style.display !== 'none'
  })

  for (const btn of buttons) {
    btn.removeAttribute('data-row-first')
    btn.removeAttribute('data-row-last')
  }

  if (buttons.length === 0) {
    isWrapped.value = false
    container.removeAttribute('data-measured')
    return
  }

  const hasLayout = buttons.some((b) => b.offsetWidth > 0 || b.offsetHeight > 0)
  if (!hasLayout) {
    isWrapped.value = false
    container.removeAttribute('data-measured')
    buttons[0].setAttribute('data-row-first', 'true')
    buttons[buttons.length - 1].setAttribute('data-row-last', 'true')
    return
  }

  const rows: HTMLElement[][] = []
  let currentRowTop = buttons[0].offsetTop
  let currentRow: HTMLElement[] = []

  for (const btn of buttons) {
    if (currentRow.length === 0 || Math.abs(btn.offsetTop - currentRowTop) <= 4) {
      currentRow.push(btn)
    } else {
      rows.push(currentRow)
      currentRow = [btn]
      currentRowTop = btn.offsetTop
    }
  }
  if (currentRow.length > 0) {
    rows.push(currentRow)
  }

  isWrapped.value = rows.length > 1
  container.setAttribute('data-measured', 'true')

  for (const row of rows) {
    row[0].setAttribute('data-row-first', 'true')
    row[row.length - 1].setAttribute('data-row-last', 'true')
  }
}

function scheduleMeasure() {
  if (rafId !== null) return
  rafId = requestAnimationFrame(() => {
    rafId = null
    updateRowMarkers()
  })
}

onMounted(async () => {
  await nextTick()
  updateRowMarkers()

  if (typeof ResizeObserver !== 'undefined' && groupRef.value) {
    resizeObserver = new ResizeObserver(() => {
      scheduleMeasure()
    })
    resizeObserver.observe(groupRef.value)
  }

  if (typeof MutationObserver !== 'undefined' && groupRef.value) {
    mutationObserver = new MutationObserver(() => {
      scheduleMeasure()
    })
    mutationObserver.observe(groupRef.value, {
      childList: true,
      attributes: true,
      attributeFilter: ['style', 'class', 'hidden'],
    })
  }
})

onUpdated(() => {
  scheduleMeasure()
})

onUnmounted(() => {
  if (rafId !== null) {
    cancelAnimationFrame(rafId)
    rafId = null
  }
  resizeObserver?.disconnect()
  resizeObserver = null
  mutationObserver?.disconnect()
  mutationObserver = null
})
</script>

<template>
  <div
    ref="groupRef"
    class="m3e-button-group inline-flex items-center select-none"
    :class="[
      connected ? 'm3e-button-group--connected' : 'gap-3',
      isWrapped && 'is-wrapped',
    ]"
    role="group"
  >
    <slot />
  </div>
</template>

<style scoped>
.m3e-button-group {
  box-sizing: border-box;
}

.m3e-button-group :deep(.m3e-btn:not(.flex-1)) {
  flex: 0 1 auto;
}

.m3e-button-group :deep(.m3e-btn) {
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

/* Neighbor flex ("Bump & React") on hover/press across ALL unwrapped button groups */
.m3e-button-group:not(.is-wrapped):not(.flex-wrap) :deep(.m3e-btn.flex-1:hover:not(:disabled)) {
  flex-grow: 1.08;
}

.m3e-button-group:not(.is-wrapped):not(.flex-wrap) :deep(.m3e-btn.flex-1:active:not(:disabled)),
.m3e-button-group:not(.is-wrapped):not(.flex-wrap) :deep(.m3e-btn.flex-1.m3e-btn--pressed:not(:disabled)) {
  flex-grow: 1.15;
}

.m3e-button-group:not(.is-wrapped):not(.flex-wrap) :deep(.m3e-btn.flex-1:active:not(:disabled) + .m3e-btn.flex-1:not(:disabled)),
.m3e-button-group:not(.is-wrapped):not(.flex-wrap) :deep(.m3e-btn.flex-1.m3e-btn--pressed:not(:disabled) + .m3e-btn.flex-1:not(:disabled)),
.m3e-button-group:not(.is-wrapped):not(.flex-wrap) :deep(.m3e-btn.flex-1:not(:disabled):has(+ .m3e-btn.flex-1:active:not(:disabled))),
.m3e-button-group:not(.is-wrapped):not(.flex-wrap) :deep(.m3e-btn.flex-1:not(:disabled):has(+ .m3e-btn.flex-1.m3e-btn--pressed:not(:disabled))) {
  flex-grow: 0.94;
}

/* Intrinsic-width (non-flex-1) button group Bump & React on press */
.m3e-button-group:not(.is-wrapped):not(.flex-wrap) :deep(.m3e-btn:not(.flex-1):active:not(:disabled)),
.m3e-button-group:not(.is-wrapped):not(.flex-wrap) :deep(.m3e-btn:not(.flex-1).m3e-btn--pressed:not(:disabled)) {
  padding-inline: calc(var(--m3e-btn-pad-x, 16px) + 4px);
  transform: scaleX(1.03) scaleY(0.98);
}

.m3e-button-group:not(.is-wrapped):not(.flex-wrap) :deep(.m3e-btn:not(.flex-1):not(:disabled):has(+ .m3e-btn:not(.flex-1):active:not(:disabled))),
.m3e-button-group:not(.is-wrapped):not(.flex-wrap) :deep(.m3e-btn:not(.flex-1):not(:disabled):has(+ .m3e-btn:not(.flex-1).m3e-btn--pressed:not(:disabled))) {
  transform: translateX(-2px) scaleX(0.97);
}

.m3e-button-group:not(.is-wrapped):not(.flex-wrap) :deep(.m3e-btn:not(.flex-1):active:not(:disabled) + .m3e-btn:not(.flex-1):not(:disabled)),
.m3e-button-group:not(.is-wrapped):not(.flex-wrap) :deep(.m3e-btn:not(.flex-1).m3e-btn--pressed:not(:disabled) + .m3e-btn:not(.flex-1):not(:disabled)) {
  transform: translateX(2px) scaleX(0.97);
}

/* True M3E connected button group: 2px gap, 6px row-gap when wrapped */
.m3e-button-group--connected {
  gap: 2px;
}

.m3e-button-group--connected.is-wrapped,
.m3e-button-group--connected.flex-wrap {
  row-gap: 6px;
}

/* Exact half-height radius prevents spatial spring overshoot underflow to 0px */
.m3e-button-group--connected :deep(.m3e-btn) {
  --m3e-btn-square-radius: var(--m3e-btn-round-radius, 20px);
  border-radius: var(--md-sys-shape-corner-small, 8px);
}

.m3e-button-group--connected :deep(.m3e-btn.m3e-btn--text:not(.m3e-btn--selected)) {
  background-color: var(--md-sys-color-surface-container-high);
  color: var(--md-sys-color-on-surface-variant);
}

.m3e-button-group--connected :deep(.m3e-btn[data-row-first="true"]),
.m3e-button-group--connected:not([data-measured="true"]) :deep(.m3e-btn:first-child) {
  border-top-left-radius: var(--m3e-btn-round-radius, 20px);
  border-bottom-left-radius: var(--m3e-btn-round-radius, 20px);
}

.m3e-button-group--connected :deep(.m3e-btn[data-row-last="true"]),
.m3e-button-group--connected:not([data-measured="true"]) :deep(.m3e-btn:last-child) {
  border-top-right-radius: var(--m3e-btn-round-radius, 20px);
  border-bottom-right-radius: var(--m3e-btn-round-radius, 20px);
}

/* Selected button morphs to full pill */
.m3e-button-group--connected :deep(.m3e-btn.m3e-btn--toggle.m3e-btn--selected),
.m3e-button-group--connected :deep(.m3e-btn.m3e-btn--selected),
.m3e-button-group--connected :deep(.m3e-btn[aria-pressed="true"]),
.m3e-button-group--connected :deep(.m3e-btn[aria-selected="true"]) {
  border-radius: var(--m3e-btn-round-radius, 20px);
}

/* Pressed button in connected group respects per-size pressed radius on inner corners while preserving outer pill ends */
.m3e-button-group--connected :deep(.m3e-btn:active:not(:disabled)),
.m3e-button-group--connected :deep(.m3e-btn--pressed:not(:disabled)) {
  border-radius: var(--m3e-btn-pressed-radius, var(--md-sys-shape-corner-small, 8px));
}

.m3e-button-group--connected :deep(.m3e-btn[data-row-first="true"]:active:not(:disabled)),
.m3e-button-group--connected :deep(.m3e-btn--pressed[data-row-first="true"]:not(:disabled)),
.m3e-button-group--connected:not([data-measured="true"]) :deep(.m3e-btn:first-child:active:not(:disabled)),
.m3e-button-group--connected:not([data-measured="true"]) :deep(.m3e-btn--pressed:first-child:not(:disabled)) {
  border-top-left-radius: var(--m3e-btn-round-radius, 20px);
  border-bottom-left-radius: var(--m3e-btn-round-radius, 20px);
}

.m3e-button-group--connected :deep(.m3e-btn[data-row-last="true"]:active:not(:disabled)),
.m3e-button-group--connected :deep(.m3e-btn--pressed[data-row-last="true"]:not(:disabled)),
.m3e-button-group--connected:not([data-measured="true"]) :deep(.m3e-btn:last-child:active:not(:disabled)),
.m3e-button-group--connected:not([data-measured="true"]) :deep(.m3e-btn--pressed:last-child:not(:disabled)) {
  border-top-right-radius: var(--m3e-btn-round-radius, 20px);
  border-bottom-right-radius: var(--m3e-btn-round-radius, 20px);
}

.m3e-button-group--connected :deep(.m3e-btn.m3e-btn--selected:active:not(:disabled)),
.m3e-button-group--connected :deep(.m3e-btn.m3e-btn--selected.m3e-btn--pressed:not(:disabled)) {
  border-radius: var(--m3e-btn-round-radius, 20px);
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
  .m3e-button-group :deep(.m3e-btn--pressed:not(:disabled)),
  .m3e-button-group:not(.is-wrapped):not(.flex-wrap) :deep(.m3e-btn:not(.flex-1):not(:disabled):has(+ .m3e-btn:not(.flex-1):active:not(:disabled))),
  .m3e-button-group:not(.is-wrapped):not(.flex-wrap) :deep(.m3e-btn:not(.flex-1):not(:disabled):has(+ .m3e-btn:not(.flex-1).m3e-btn--pressed:not(:disabled))),
  .m3e-button-group:not(.is-wrapped):not(.flex-wrap) :deep(.m3e-btn:not(.flex-1):active:not(:disabled) + .m3e-btn:not(.flex-1):not(:disabled)),
  .m3e-button-group:not(.is-wrapped):not(.flex-wrap) :deep(.m3e-btn:not(.flex-1).m3e-btn--pressed:not(:disabled) + .m3e-btn:not(.flex-1):not(:disabled)) {
    flex-grow: 0;
    padding-inline: var(--m3e-btn-pad-x, 16px);
    transform: none !important;
  }
  .m3e-button-group :deep(.m3e-btn.flex-1:hover:not(:disabled)),
  .m3e-button-group :deep(.m3e-btn.flex-1:active:not(:disabled)),
  .m3e-button-group :deep(.m3e-btn.flex-1.m3e-btn--pressed:not(:disabled)),
  .m3e-button-group:not(.is-wrapped):not(.flex-wrap) :deep(.m3e-btn.flex-1:active:not(:disabled) + .m3e-btn.flex-1:not(:disabled)),
  .m3e-button-group:not(.is-wrapped):not(.flex-wrap) :deep(.m3e-btn.flex-1.m3e-btn--pressed:not(:disabled) + .m3e-btn.flex-1:not(:disabled)),
  .m3e-button-group:not(.is-wrapped):not(.flex-wrap) :deep(.m3e-btn.flex-1:not(:disabled):has(+ .m3e-btn.flex-1:active:not(:disabled))),
  .m3e-button-group:not(.is-wrapped):not(.flex-wrap) :deep(.m3e-btn.flex-1:not(:disabled):has(+ .m3e-btn.flex-1.m3e-btn--pressed:not(:disabled))) {
    flex-grow: 1;
  }
}
</style>
