<script lang="ts">
export type M3CanonicalShapeName =
  | 'circle'
  | 'square'
  | 'slanted'
  | 'arch'
  | 'fan'
  | 'arrow'
  | 'semicircle'
  | 'oval'
  | 'pill'
  | 'triangle'
  | 'diamond'
  | 'clam-shell'
  | 'pentagon'
  | 'gem'
  | 'sunny'
  | 'very-sunny'
  | '4-sided-cookie'
  | '6-sided-cookie'
  | '7-sided-cookie'
  | '9-sided-cookie'
  | '12-sided-cookie'
  | 'ghost-ish'
  | '4-leaf-clover'
  | '8-leaf-clover'
  | 'burst'
  | 'soft-burst'
  | 'boom'
  | 'soft-boom'
  | 'flower'
  | 'puffy'
  | 'puffy-diamond'
  | 'pixel-circle'
  | 'pixel-triangle'
  | 'bun'
  | 'heart'
  | 'hexagon'

export type M3ShapeAlias =
  | 'cookie-4-sided'
  | 'cookie-6-sided'
  | 'cookie-7-sided'
  | 'cookie-9-sided'
  | 'cookie-12-sided'
  | 'clover-4-leaf'
  | 'clover-8-leaf'
  | 'ghostish'

export type M3ShapeName = M3CanonicalShapeName | M3ShapeAlias

export type M3ShapeTone =
  | 'primary'
  | 'secondary'
  | 'tertiary'
  | 'error'
  | 'success'
  | 'warning'
  | 'surface'
  | 'surface-high'
  | 'custom'

const SHAPE_ALIASES: Record<M3ShapeAlias, M3CanonicalShapeName> = {
  'cookie-4-sided': '4-sided-cookie',
  'cookie-6-sided': '6-sided-cookie',
  'cookie-7-sided': '7-sided-cookie',
  'cookie-9-sided': '9-sided-cookie',
  'cookie-12-sided': '12-sided-cookie',
  'clover-4-leaf': '4-leaf-clover',
  'clover-8-leaf': '8-leaf-clover',
  ghostish: 'ghost-ish',
}

export function normalizeShapeName(name: M3ShapeName): M3CanonicalShapeName {
  return (SHAPE_ALIASES as Record<string, M3CanonicalShapeName>)[name] ?? (name as M3CanonicalShapeName)
}
</script>

<script setup lang="ts">
import { computed, ref } from 'vue'

interface Props {
  name: M3ShapeName
  hoverName?: M3ShapeName
  size?: number | string
  tone?: M3ShapeTone
  color?: string
  contentColor?: string
  mask?: boolean
  interactive?: boolean
  ariaLabel?: string
}

const props = withDefaults(defineProps<Props>(), {
  hoverName: undefined,
  size: 48,
  tone: 'primary',
  color: undefined,
  contentColor: undefined,
  mask: false,
  interactive: true,
  ariaLabel: undefined,
})

const isHovered = ref(false)

function prefersReducedMotion(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
    return false
  }
  return window.matchMedia('(prefers-reduced-motion: reduce)').matches
}

const cssSize = computed(() => {
  return typeof props.size === 'number' ? `${props.size}px` : props.size
})

const activeName = computed<M3CanonicalShapeName>(() => {
  if (props.interactive && isHovered.value && props.hoverName && !prefersReducedMotion()) {
    return normalizeShapeName(props.hoverName)
  }
  return normalizeShapeName(props.name)
})

const TONE_MAP: Record<Exclude<M3ShapeTone, 'custom'>, { bg: string; fg: string }> = {
  primary: {
    bg: 'var(--md-sys-color-primary-container)',
    fg: 'var(--md-sys-color-on-primary-container)',
  },
  secondary: {
    bg: 'var(--md-sys-color-secondary-container)',
    fg: 'var(--md-sys-color-on-secondary-container)',
  },
  tertiary: {
    bg: 'var(--md-sys-color-tertiary-container)',
    fg: 'var(--md-sys-color-on-tertiary-container)',
  },
  error: {
    bg: 'var(--md-sys-color-error-container)',
    fg: 'var(--md-sys-color-on-error-container)',
  },
  success: {
    bg: 'var(--md-sys-color-success-container)',
    fg: 'var(--md-sys-color-on-success-container)',
  },
  warning: {
    bg: 'var(--md-sys-color-warning-container)',
    fg: 'var(--md-sys-color-on-warning-container)',
  },
  surface: {
    bg: 'var(--md-sys-color-surface-container)',
    fg: 'var(--md-sys-color-on-surface-variant)',
  },
  'surface-high': {
    bg: 'var(--md-sys-color-surface-container-high)',
    fg: 'var(--md-sys-color-on-surface-variant)',
  },
}

const resolvedBg = computed(() => {
  if (props.color) return props.color
  if (props.tone === 'custom') return 'transparent'
  return TONE_MAP[props.tone].bg
})

const resolvedContentColor = computed(() => {
  if (props.contentColor) return props.contentColor
  if (props.tone === 'custom') return 'currentColor'
  return TONE_MAP[props.tone].fg
})

function onMouseEnter() {
  if (!props.interactive) return
  isHovered.value = true
}

function onMouseLeave() {
  isHovered.value = false
}
</script>

<template>
  <div
    v-if="mask"
    class="m3-shape m3-shape--mask relative inline-flex shrink-0 items-center justify-center select-none"
    :class="[interactive && 'm3-shape--interactive', interactive && isHovered && 'is-hovered']"
    :style="{ width: cssSize, height: cssSize }"
    @mouseenter="onMouseEnter"
    @mouseleave="onMouseLeave"
  >
    <md-shape
      class="m3-shape__masked block h-full w-full"
      :name="activeName"
      :size="cssSize"
      :color="color || undefined"
      :aria-label="ariaLabel || undefined"
      mask
    >
      <slot />
    </md-shape>
  </div>
  <div
    v-else
    class="m3-shape relative inline-flex shrink-0 items-center justify-center select-none"
    :class="[interactive && 'm3-shape--interactive', interactive && isHovered && 'is-hovered']"
    :style="{ width: cssSize, height: cssSize, color: resolvedContentColor }"
    :role="ariaLabel ? 'img' : undefined"
    :aria-label="ariaLabel || undefined"
    @mouseenter="onMouseEnter"
    @mouseleave="onMouseLeave"
  >
    <md-shape
      class="m3-shape__bg pointer-events-none"
      :name="activeName"
      :size="cssSize"
      :color="resolvedBg"
      aria-hidden="true"
    />
    <span class="m3-shape__content relative z-[1] flex items-center justify-center">
      <slot />
    </span>
  </div>
</template>

<style scoped>
.m3-shape__bg {
  position: absolute;
  inset: 0;
  display: block;
  width: 100%;
  height: 100%;
}

.m3-shape--interactive .m3-shape__bg,
.m3-shape--interactive .m3-shape__masked {
  transition: transform var(--md-sys-motion-spatial-fast);
}

.m3-shape--interactive:hover .m3-shape__bg,
.m3-shape--interactive.is-hovered .m3-shape__bg,
.group:hover .m3-shape--interactive .m3-shape__bg,
.m3-shape--interactive:hover .m3-shape__masked,
.m3-shape--interactive.is-hovered .m3-shape__masked,
.group:hover .m3-shape--interactive .m3-shape__masked {
  transform: scale(1.04) rotate(3deg);
}

@media (prefers-reduced-motion: reduce) {
  .m3-shape--interactive .m3-shape__bg,
  .m3-shape--interactive .m3-shape__masked {
    transition: none !important;
  }

  .m3-shape--interactive:hover .m3-shape__bg,
  .m3-shape--interactive.is-hovered .m3-shape__bg,
  .group:hover .m3-shape--interactive .m3-shape__bg,
  .m3-shape--interactive:hover .m3-shape__masked,
  .m3-shape--interactive.is-hovered .m3-shape__masked,
  .group:hover .m3-shape--interactive .m3-shape__masked {
    transform: none !important;
  }
}
</style>
