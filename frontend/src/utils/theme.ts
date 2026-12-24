import { ref } from 'vue'
import {
  applyDynamicTheme,
  createTonalPalettes,
  generateM3Scheme,
  hexToRgb,
  rgbToHct,
  TonalPalette,
} from '@materialwebunofficial/md3e-web'
import { tauriInvoke, Events } from '../tauri-compat/wails-runtime'

export type M3PaletteVariant = 'tonal-spot' | 'vibrant' | 'expressive'
export type ColorSchemePreference = 'system' | 'light' | 'dark'

export interface VariantOption {
  id: M3PaletteVariant
  label: string
  description: string
  icon: string
}

export const PALETTE_VARIANTS: VariantOption[] = [
  {
    id: 'tonal-spot',
    label: 'Tonal spot',
    description: 'Android standard, calm and balanced tones',
    icon: 'palette',
  },
  {
    id: 'vibrant',
    label: 'Vibrant',
    description: 'High chroma, rich and punchy colors',
    icon: 'auto_awesome',
  },
  {
    id: 'expressive',
    label: 'Expressive',
    description: 'Complementary tertiary hues, high contrast',
    icon: 'flare',
  },
]

export interface ThemePreset {
  id: string
  name: string
  seed: string
  primary: string
  container: string
  tertiary: string
}

export const THEME_PRESETS: ThemePreset[] = [
  {
    id: 'azure',
    name: 'Azure Blue',
    seed: '#00639B',
    primary: '#00639B',
    container: '#D0E4FF',
    tertiary: '#6A5779',
  },
  {
    id: 'purple',
    name: 'Iris Purple',
    seed: '#6750A4',
    primary: '#6750A4',
    container: '#EADDFF',
    tertiary: '#7D5260',
  },
  {
    id: 'green',
    name: 'Forest Green',
    seed: '#006C4C',
    primary: '#006C4C',
    container: '#8EF7C7',
    tertiary: '#3E6374',
  },
  {
    id: 'amber',
    name: 'Amber Gold',
    seed: '#855300',
    primary: '#855300',
    container: '#FFDDB3',
    tertiary: '#53643E',
  },
  {
    id: 'coral',
    name: 'Coral Terracotta',
    seed: '#9C4332',
    primary: '#9C4332',
    container: '#FFDAD3',
    tertiary: '#6F5D2F',
  },
  {
    id: 'berry',
    name: 'Crimson Berry',
    seed: '#984061',
    primary: '#984061',
    container: '#FFD9E2',
    tertiary: '#7C5635',
  },
  {
    id: 'teal',
    name: 'Ocean Teal',
    seed: '#00687A',
    primary: '#00687A',
    container: '#AFECF8',
    tertiary: '#575C7E',
  },
  {
    id: 'slate',
    name: 'Charcoal Slate',
    seed: '#555F6C',
    primary: '#555F6C',
    container: '#D9E3F3',
    tertiary: '#625E62',
  },
]

const SEED_STORAGE_KEY = 'lumen_theme_seed'
const VARIANT_STORAGE_KEY = 'lumen_theme_variant'
const THEME_MODE_STORAGE_KEY = 'lumen_theme_mode'
const COLOR_SCHEME_STORAGE_KEY = 'lumen_color_scheme'

export const isMatugenSupported = ref(false)
export const isMatugenActive = ref(false)
export const matugenSource = ref<string | null>(null)
export const matugenColors = ref<Record<string, string> | null>(null)

function getInitialSeed(): string {
  if (typeof localStorage !== 'undefined') {
    const saved = localStorage.getItem(SEED_STORAGE_KEY)
    if (saved && THEME_PRESETS.some(p => p.seed.toLowerCase() === saved.toLowerCase())) {
      return saved
    }
  }
  return '#00639B'
}

function getInitialVariant(): M3PaletteVariant {
  if (typeof localStorage !== 'undefined') {
    const saved = localStorage.getItem(VARIANT_STORAGE_KEY)
    if (saved === 'tonal-spot' || saved === 'vibrant' || saved === 'expressive') {
      return saved
    }
  }
  return 'expressive'
}

function getInitialColorScheme(): ColorSchemePreference {
  if (typeof localStorage !== 'undefined') {
    const saved = localStorage.getItem(COLOR_SCHEME_STORAGE_KEY)
    if (saved === 'system' || saved === 'light' || saved === 'dark') {
      return saved
    }
  }
  return 'dark'
}

function resolveColorSchemeIsDark(pref: ColorSchemePreference): boolean {
  if (pref === 'dark') return true
  if (pref === 'light') return false
  if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
    return window.matchMedia('(prefers-color-scheme: dark)').matches
  }
  return true
}

export function syncDocumentColorScheme(isDark: boolean) {
  if (typeof document === 'undefined') return
  const root = document.documentElement
  root.classList.toggle('dark', isDark)
  root.classList.toggle('light', !isDark)
  root.setAttribute('data-theme', isDark ? 'dark' : 'light')
  root.style.colorScheme = isDark ? 'dark' : 'light'
}

export const currentThemeSeed = ref<string>(getInitialSeed())
export const currentPaletteVariant = ref<M3PaletteVariant>(getInitialVariant())
export const currentColorScheme = ref<ColorSchemePreference>(getInitialColorScheme())
export const resolvedIsDark = ref<boolean>(resolveColorSchemeIsDark(currentColorScheme.value))
export const themePulseCounter = ref(0)

const HEX_COLOR_RE = /^#(?:[0-9a-fA-F]{3}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})$/

function safeHexColor(val: unknown): string | undefined {
  if (typeof val !== 'string') return undefined
  const trimmed = val.trim()
  return HEX_COLOR_RE.test(trimmed) ? trimmed : undefined
}

function hexRelativeLuminance(hex: string): number | null {
  const clean = hex.replace('#', '')
  let r: number
  let g: number
  let b: number
  if (clean.length === 3) {
    r = parseInt(clean[0] + clean[0], 16) / 255
    g = parseInt(clean[1] + clean[1], 16) / 255
    b = parseInt(clean[2] + clean[2], 16) / 255
  } else if (clean.length === 6 || clean.length === 8) {
    r = parseInt(clean.slice(0, 2), 16) / 255
    g = parseInt(clean.slice(2, 4), 16) / 255
    b = parseInt(clean.slice(4, 6), 16) / 255
  } else {
    return null
  }
  const linearize = (c: number) => (c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4))
  return 0.2126 * linearize(r) + 0.7152 * linearize(g) + 0.0722 * linearize(b)
}

export interface FaviconSchemeColors {
  primary?: string
  secondary?: string
  tertiary?: string
  primaryContainer?: string
  onSurface?: string
}

function resolveRootColor(prop: string): string | undefined {
  if (typeof document === 'undefined') return undefined
  const root = document.documentElement
  const inlineVal = safeHexColor(root.style.getPropertyValue(prop))
  if (inlineVal) return inlineVal
  if (typeof getComputedStyle === 'function') {
    return safeHexColor(getComputedStyle(root).getPropertyValue(prop))
  }
  return undefined
}

export function updateAppFavicon(primaryColor: string, schemeColors?: FaviconSchemeColors) {
  if (typeof document === 'undefined') return
  const safeColor = safeHexColor(primaryColor)
  if (!safeColor) return
  const blade1 = safeHexColor(schemeColors?.primary) || resolveRootColor('--md-sys-color-primary') || safeColor
  const blade2 = safeHexColor(schemeColors?.secondary) || resolveRootColor('--md-sys-color-secondary') || safeColor
  const blade3 = safeHexColor(schemeColors?.tertiary) || resolveRootColor('--md-sys-color-tertiary') || safeColor
  const blade4 = safeHexColor(schemeColors?.primaryContainer) || resolveRootColor('--md-sys-color-primary-container') || safeColor
  const center = safeHexColor(schemeColors?.onSurface) || resolveRootColor('--md-sys-color-on-surface') || safeColor
  try {
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 108 108"><rect width="108" height="108" rx="24" fill="${safeColor}"/><g transform="rotate(0 54 54)"><path fill="${blade1}" d="M 54,26 C 65,26 76,36 76,47 C 76,52 70,54 63,54 C 59,44 54,35 54,26 Z"/></g><g transform="rotate(90 54 54)"><path fill="${blade2}" d="M 54,26 C 65,26 76,36 76,47 C 76,52 70,54 63,54 C 59,44 54,35 54,26 Z"/></g><g transform="rotate(180 54 54)"><path fill="${blade3}" d="M 54,26 C 65,26 76,36 76,47 C 76,52 70,54 63,54 C 59,44 54,35 54,26 Z"/></g><g transform="rotate(270 54 54)"><path fill="${blade4}" d="M 54,26 C 65,26 76,36 76,47 C 76,52 70,54 63,54 C 59,44 54,35 54,26 Z"/></g><circle cx="54" cy="54" r="7" fill="${center}"/></svg>`
    const blob = new Blob([svg], { type: 'image/svg+xml' })
    const url = URL.createObjectURL(blob)
    let link = document.querySelector<HTMLLinkElement>("link[rel*='icon']")
    if (!link) {
      link = document.createElement('link')
      link.rel = 'icon'
      document.head.appendChild(link)
    }
    if (link.href.startsWith('blob:')) {
      URL.revokeObjectURL(link.href)
    }
    link.type = 'image/svg+xml'
    link.href = url
  } catch (e) {
    console.warn('Failed to update favicon:', e)
  }
}

export function applyMatugenPalette(colors: Record<string, string>) {
  if (typeof document === 'undefined') return
  const root = document.documentElement
  const isDark = resolvedIsDark.value
  syncDocumentColorScheme(isDark)
  clearMatugenInlineOverrides()

  for (const [key, val] of Object.entries(colors)) {
    const safeVal = safeHexColor(val)
    if (safeVal) {
      const token = key.startsWith('--') ? key : `--md-sys-color-${key.replace(/_/g, '-')}`
      root.style.setProperty(token, safeVal)
    }
  }

  // Synchronize CSS custom property semantic mappings
  const surface = safeHexColor(colors.surface) || safeHexColor(colors['--md-sys-color-surface'])
  const onSurface = safeHexColor(colors.on_surface) || safeHexColor(colors['--md-sys-color-on-surface'])
  const surfaceContainer = safeHexColor(colors.surface_container) || safeHexColor(colors['--md-sys-color-surface-container'])
  const surfaceContainerHigh = safeHexColor(colors.surface_container_high) || safeHexColor(colors['--md-sys-color-surface-container-high'])
  const primary = safeHexColor(colors.primary) || safeHexColor(colors['--md-sys-color-primary'])
  const onPrimary = safeHexColor(colors.on_primary) || safeHexColor(colors['--md-sys-color-on-primary'])
  const primaryContainer = safeHexColor(colors.primary_container) || safeHexColor(colors['--md-sys-color-primary-container'])
  const secondaryRole = safeHexColor(colors.secondary) || safeHexColor(colors['--md-sys-color-secondary'])
  const tertiaryRole = safeHexColor(colors.tertiary) || safeHexColor(colors['--md-sys-color-tertiary'])
  const secondary = safeHexColor(colors.secondary_container) || secondaryRole || safeHexColor(colors['--md-sys-color-secondary-container'])
  const onSecondary = safeHexColor(colors.on_secondary_container) || safeHexColor(colors.on_secondary) || safeHexColor(colors['--md-sys-color-on-secondary-container'])
  const outlineVariant = safeHexColor(colors.outline_variant) || safeHexColor(colors['--md-sys-color-outline-variant'])
  const error = safeHexColor(colors.error) || safeHexColor(colors['--md-sys-color-error'])
  const onError = safeHexColor(colors.on_error) || safeHexColor(colors['--md-sys-color-on-error'])
  const inverseSurface = safeHexColor(colors.inverse_surface) || safeHexColor(colors['--md-sys-color-inverse-surface'])
  const inverseOnSurface = safeHexColor(colors.inverse_on_surface) || safeHexColor(colors['--md-sys-color-inverse-on-surface'])
  const inversePrimary = safeHexColor(colors.inverse_primary) || safeHexColor(colors['--md-sys-color-inverse-primary'])

  if (surface) root.style.setProperty('--background', surface)
  if (onSurface) root.style.setProperty('--foreground', onSurface)
  if (surfaceContainer) root.style.setProperty('--card', surfaceContainer)
  if (surfaceContainerHigh) root.style.setProperty('--popover', surfaceContainerHigh)
  if (primary) {
    root.style.setProperty('--primary', primary)
    root.style.setProperty('--ring', primary)
    updateAppFavicon(primary, {
      primary,
      secondary: secondaryRole,
      tertiary: tertiaryRole,
      primaryContainer,
      onSurface,
    })
  }
  if (onPrimary) root.style.setProperty('--primary-foreground', onPrimary)
  if (secondary) root.style.setProperty('--secondary', secondary)
  if (onSecondary) root.style.setProperty('--secondary-foreground', onSecondary)
  if (outlineVariant) {
    root.style.setProperty('--border', outlineVariant)
    root.style.setProperty('--input', outlineVariant)
  }
  if (error) root.style.setProperty('--destructive', error)
  if (onError) root.style.setProperty('--destructive-foreground', onError)

  if (inverseSurface) root.style.setProperty('--md-sys-color-inverse-surface', inverseSurface)
  if (inverseOnSurface) root.style.setProperty('--md-sys-color-inverse-on-surface', inverseOnSurface)
  if (inversePrimary) root.style.setProperty('--md-sys-color-inverse-primary', inversePrimary)

  const activeSeed =
    safeHexColor(colors.seed) ||
    primary ||
    currentThemeSeed.value

  const invSurfaceLum = inverseSurface ? hexRelativeLuminance(inverseSurface) : null
  const invOnSurfaceLum = inverseOnSurface ? hexRelativeLuminance(inverseOnSurface) : null
  const inverseNeedsFix =
    !inverseSurface ||
    !inverseOnSurface ||
    !inversePrimary ||
    invSurfaceLum === null ||
    invOnSurfaceLum === null ||
    (isDark && (invSurfaceLum < 0.45 || invOnSurfaceLum > 0.35)) ||
    (!isDark && (invSurfaceLum > 0.25 || invOnSurfaceLum < 0.55))

  if (inverseNeedsFix) {
    applyInverseSurfaceTokens(activeSeed, currentPaletteVariant.value, isDark)
  }

  applyHarmonizedSemanticTokens(activeSeed, currentPaletteVariant.value, isDark)

  themePulseCounter.value++
}

const MATUGEN_SEMANTIC_VARS = [
  '--background',
  '--foreground',
  '--card',
  '--popover',
  '--primary',
  '--ring',
  '--primary-foreground',
  '--secondary',
  '--secondary-foreground',
  '--border',
  '--input',
  '--destructive',
  '--destructive-foreground',
  '--success',
  '--success-foreground',
] as const

const SUCCESS_BASE_HUE = 145
const WARNING_BASE_HUE = 68

function normalizeSixCharHex(hex: string): string {
  const clean = hex.trim().replace(/^#/, '')
  if (clean.length === 3) {
    return `#${clean[0]}${clean[0]}${clean[1]}${clean[1]}${clean[2]}${clean[2]}`
  }
  if (clean.length === 8) {
    return `#${clean.slice(0, 6)}`
  }
  return `#${clean.slice(0, 6)}`
}

function harmonizeHue(baseHue: number, seedHue: number): number {
  const diff = ((seedHue - baseHue + 540) % 360) - 180
  const shift = Math.min(Math.abs(diff) * 0.5, 15) * Math.sign(diff)
  return (((baseHue + shift) % 360) + 360) % 360
}

export function applyHarmonizedSemanticTokens(
  seedHex: string,
  variant: M3PaletteVariant = currentPaletteVariant.value,
  isDark: boolean = resolvedIsDark.value,
) {
  if (typeof document === 'undefined') return
  const safeSeed = safeHexColor(seedHex) || currentThemeSeed.value
  const normalizedHex = normalizeSixCharHex(safeSeed)
  const { r, g, b } = hexToRgb(normalizedHex)
  const seedHct = rgbToHct(r, g, b)

  const successHue = harmonizeHue(SUCCESS_BASE_HUE, seedHct.hue)
  const warningHue = harmonizeHue(WARNING_BASE_HUE, seedHct.hue)

  const successChroma = variant === 'vibrant' ? 48 : variant === 'expressive' ? 45 : 42
  const warningChroma = variant === 'vibrant' ? 62 : variant === 'expressive' ? 58 : 54

  const successPalette = new TonalPalette(successHue, successChroma)
  const warningPalette = new TonalPalette(warningHue, warningChroma)

  const baseTone = isDark ? 80 : 40
  const onTone = isDark ? 20 : 100
  const containerTone = isDark ? 30 : 90
  const onContainerTone = isDark ? 90 : 10

  const success = successPalette.tone(baseTone)
  const onSuccess = successPalette.tone(onTone)
  const successContainer = successPalette.tone(containerTone)
  const onSuccessContainer = successPalette.tone(onContainerTone)

  const warning = warningPalette.tone(baseTone)
  const onWarning = warningPalette.tone(onTone)
  const warningContainer = warningPalette.tone(containerTone)
  const onWarningContainer = warningPalette.tone(onContainerTone)

  const root = document.documentElement
  root.style.setProperty('--md-sys-color-success', success)
  root.style.setProperty('--md-sys-color-on-success', onSuccess)
  root.style.setProperty('--md-sys-color-success-container', successContainer)
  root.style.setProperty('--md-sys-color-on-success-container', onSuccessContainer)

  root.style.setProperty('--md-sys-color-warning', warning)
  root.style.setProperty('--md-sys-color-on-warning', onWarning)
  root.style.setProperty('--md-sys-color-warning-container', warningContainer)
  root.style.setProperty('--md-sys-color-on-warning-container', onWarningContainer)

  root.style.setProperty('--success', success)
  root.style.setProperty('--success-foreground', onSuccess)
}

export function applyInverseSurfaceTokens(
  seedHex: string,
  variant: M3PaletteVariant = currentPaletteVariant.value,
  isDark: boolean = resolvedIsDark.value,
) {
  if (typeof document === 'undefined') return
  const safeSeed = safeHexColor(seedHex) || currentThemeSeed.value
  const normalizedHex = normalizeSixCharHex(safeSeed)
  const root = document.documentElement

  try {
    const palettes = createTonalPalettes(normalizedHex, variant, isDark)
    const inverseSurface = isDark ? palettes.neutral.tone(90) : palettes.neutral.tone(20)
    const inverseOnSurface = isDark ? palettes.neutral.tone(20) : palettes.neutral.tone(95)
    const inversePrimary = isDark ? palettes.primary.tone(40) : palettes.primary.tone(80)

    root.style.setProperty('--md-sys-color-inverse-surface', inverseSurface)
    root.style.setProperty('--md-sys-color-inverse-on-surface', inverseOnSurface)
    root.style.setProperty('--md-sys-color-inverse-primary', inversePrimary)
  } catch {
    root.style.setProperty('--md-sys-color-inverse-surface', isDark ? '#e2e8f0' : '#2d3136')
    root.style.setProperty('--md-sys-color-inverse-on-surface', isDark ? '#28313d' : '#f0f0f3')
    root.style.setProperty('--md-sys-color-inverse-primary', isDark ? '#00639b' : '#a8c7fa')
  }
}

function clearMatugenInlineOverrides() {
  if (typeof document === 'undefined') return
  const root = document.documentElement
  for (const prop of MATUGEN_SEMANTIC_VARS) {
    root.style.removeProperty(prop)
  }
  for (const prop of Array.from(root.style)) {
    if (prop.startsWith('--md-sys-color-')) {
      root.style.removeProperty(prop)
    }
  }
}

export function applyTheme(
  seed: string = currentThemeSeed.value,
  variant: M3PaletteVariant = currentPaletteVariant.value,
  isDark: boolean = resolvedIsDark.value,
) {
  syncDocumentColorScheme(isDark)
  clearMatugenInlineOverrides()
  let appliedScheme: Record<string, string> | undefined
  try {
    const tokens = applyDynamicTheme(seed, isDark, variant)
    const scheme = tokens && tokens['--md-sys-color-inverse-surface']
      ? tokens
      : generateM3Scheme(seed, isDark, variant)
    appliedScheme = scheme
    if (typeof document !== 'undefined') {
      const root = document.documentElement
      if (scheme['--md-sys-color-inverse-surface']) {
        root.style.setProperty('--md-sys-color-inverse-surface', scheme['--md-sys-color-inverse-surface'])
      }
      if (scheme['--md-sys-color-inverse-on-surface']) {
        root.style.setProperty('--md-sys-color-inverse-on-surface', scheme['--md-sys-color-inverse-on-surface'])
      }
      if (scheme['--md-sys-color-inverse-primary']) {
        root.style.setProperty('--md-sys-color-inverse-primary', scheme['--md-sys-color-inverse-primary'])
      }
    }
  } catch (e) {
    console.warn('Failed to apply dynamic theme:', e)
  }
  applyInverseSurfaceTokens(seed, variant, isDark)
  applyHarmonizedSemanticTokens(seed, variant, isDark)
  updateAppFavicon(seed, appliedScheme ? {
    primary: appliedScheme['--md-sys-color-primary'],
    secondary: appliedScheme['--md-sys-color-secondary'],
    tertiary: appliedScheme['--md-sys-color-tertiary'],
    primaryContainer: appliedScheme['--md-sys-color-primary-container'],
    onSurface: appliedScheme['--md-sys-color-on-surface'],
  } : undefined)
  themePulseCounter.value++
}

export function setThemeSeed(seed: string) {
  matugenRequestSeq++
  if (isMatugenActive.value) {
    isMatugenActive.value = false
    if (typeof localStorage !== 'undefined') {
      localStorage.setItem(THEME_MODE_STORAGE_KEY, 'preset')
    }
  }
  currentThemeSeed.value = seed
  if (typeof localStorage !== 'undefined') {
    localStorage.setItem(SEED_STORAGE_KEY, seed)
  }
  applyTheme(seed, currentPaletteVariant.value, resolvedIsDark.value)
}

export function setPaletteVariant(variant: M3PaletteVariant) {
  currentPaletteVariant.value = variant
  if (typeof localStorage !== 'undefined') {
    localStorage.setItem(VARIANT_STORAGE_KEY, variant)
  }
  if (!isMatugenActive.value) {
    applyTheme(currentThemeSeed.value, variant, resolvedIsDark.value)
  } else {
    applyMatugenColorsOrSeed(matugenColors.value || {})
  }
}

let matugenRequestSeq = 0
let colorSchemeRequestSeq = 0

async function refreshActiveThemeForMode() {
  const reqSeq = ++colorSchemeRequestSeq
  const dark = resolvedIsDark.value
  syncDocumentColorScheme(dark)

  if (isMatugenActive.value) {
    try {
      const colors = await tauriInvoke<Record<string, string>>('get_matugen_colors', { dark })
      if (reqSeq !== colorSchemeRequestSeq || !isMatugenActive.value) {
        return
      }
      if (colors && Object.keys(colors).length > 0) {
        matugenColors.value = colors
        applyMatugenColorsOrSeed(colors)
        return
      }
    } catch {
      // Fall back to cached colors or preset below
    }
    if (matugenColors.value && Object.keys(matugenColors.value).length > 0) {
      applyMatugenColorsOrSeed(matugenColors.value)
      return
    }
  }

  applyTheme(currentThemeSeed.value, currentPaletteVariant.value, dark)
}

export async function setColorScheme(mode: ColorSchemePreference) {
  currentColorScheme.value = mode
  if (typeof localStorage !== 'undefined') {
    localStorage.setItem(COLOR_SCHEME_STORAGE_KEY, mode)
  }
  resolvedIsDark.value = resolveColorSchemeIsDark(mode)
  await refreshActiveThemeForMode()
}

let mediaQueryAttached = false

function ensureSystemColorSchemeListener() {
  if (mediaQueryAttached || typeof window === 'undefined' || typeof window.matchMedia !== 'function') {
    return
  }
  mediaQueryAttached = true
  const mql = window.matchMedia('(prefers-color-scheme: dark)')
  const handleChange = (e: MediaQueryListEvent) => {
    if (currentColorScheme.value === 'system') {
      resolvedIsDark.value = e.matches
      void refreshActiveThemeForMode()
    }
  }
  if (typeof mql.addEventListener === 'function') {
    mql.addEventListener('change', handleChange)
  }
}

export async function setMatugenEnabled(enabled: boolean) {
  const reqSeq = ++matugenRequestSeq
  isMatugenActive.value = enabled
  if (typeof localStorage !== 'undefined') {
    localStorage.setItem(THEME_MODE_STORAGE_KEY, enabled ? 'matugen' : 'preset')
  }

  if (enabled) {
    try {
      const colors = await tauriInvoke<Record<string, string>>('get_matugen_colors', {
        dark: resolvedIsDark.value,
      })
      if (reqSeq !== matugenRequestSeq || !isMatugenActive.value) {
        return
      }
      if (colors && Object.keys(colors).length > 0) {
        matugenColors.value = colors
        applyMatugenColorsOrSeed(colors)
        return
      }
      if (matugenColors.value && Object.keys(matugenColors.value).length > 0) {
        applyMatugenColorsOrSeed(matugenColors.value)
        return
      }
    } catch (err) {
      console.debug('Failed to fetch matugen colors:', err)
      if (reqSeq !== matugenRequestSeq) {
        return
      }
    }
    isMatugenActive.value = false
    if (typeof localStorage !== 'undefined') {
      localStorage.setItem(THEME_MODE_STORAGE_KEY, 'preset')
    }
    clearMatugenInlineOverrides()
    applyTheme(currentThemeSeed.value, currentPaletteVariant.value, resolvedIsDark.value)
  } else {
    clearMatugenInlineOverrides()
    applyTheme(currentThemeSeed.value, currentPaletteVariant.value, resolvedIsDark.value)
  }
}

const presetPreviewCache = new Map<string, { primary: string; container: string; tertiary: string }>()

export function getPresetPreviewColors(
  preset: ThemePreset,
  variant: M3PaletteVariant = currentPaletteVariant.value,
  isDark: boolean = resolvedIsDark.value,
) {
  const cacheKey = `${preset.id}:${variant}:${isDark ? 'dark' : 'light'}`
  const cached = presetPreviewCache.get(cacheKey)
  if (cached) {
    return cached
  }

  let result = {
    primary: preset.primary,
    container: preset.container,
    tertiary: preset.tertiary,
  }

  try {
    const scheme = generateM3Scheme(preset.seed, isDark, variant)
    if (scheme && scheme['--md-sys-color-primary']) {
      result = {
        primary: scheme['--md-sys-color-primary'],
        container: scheme['--md-sys-color-primary-container'],
        tertiary: scheme['--md-sys-color-tertiary'],
      }
    }
  } catch {
    // fallback
  }

  presetPreviewCache.set(cacheKey, result)
  return result
}

export function cycleNextTheme() {
  if (isMatugenSupported.value) {
    if (!isMatugenActive.value && matugenColors.value) {
      // Switch into Matugen dynamic
      void setMatugenEnabled(true)
      return
    }
  }

  isMatugenActive.value = false
  if (typeof localStorage !== 'undefined') {
    localStorage.setItem(THEME_MODE_STORAGE_KEY, 'preset')
  }

  const currentIndex = THEME_PRESETS.findIndex(
    p => p.seed.toLowerCase() === currentThemeSeed.value.toLowerCase()
  )
  const nextIndex = (currentIndex + 1) % THEME_PRESETS.length
  setThemeSeed(THEME_PRESETS[nextIndex].seed)
}

function applyMatugenColorsOrSeed(colors: Record<string, string>) {
  const surface =
    safeHexColor(colors.surface) ||
    safeHexColor(colors['--md-sys-color-surface']) ||
    safeHexColor(colors.background) ||
    safeHexColor(colors['--md-sys-color-background'])
  const onSurface = safeHexColor(colors.on_surface) || safeHexColor(colors['--md-sys-color-on-surface'])
  const hasFullPalette = Boolean(surface || onSurface)
  const seedCandidate =
    safeHexColor(colors.seed) ||
    safeHexColor(colors.primary) ||
    safeHexColor(colors['--md-sys-color-primary']) ||
    currentThemeSeed.value

  if (!hasFullPalette) {
    applyTheme(seedCandidate, currentPaletteVariant.value, resolvedIsDark.value)
    return
  }

  // If a flat matugen file supplies dark-surface colors while in Light Mode (or light-surface in Dark Mode),
  // fall back cleanly to generating the full scheme from the seed so contrast stays readable.
  if (surface) {
    const lum = hexRelativeLuminance(surface)
    if (lum !== null) {
      if (!resolvedIsDark.value && lum < 0.45) {
        applyTheme(seedCandidate, currentPaletteVariant.value, false)
        return
      }
      if (resolvedIsDark.value && lum > 0.55) {
        applyTheme(seedCandidate, currentPaletteVariant.value, true)
        return
      }
    }
  }

  applyMatugenPalette(colors)
}

export async function initTheme() {
  const seed = getInitialSeed()
  const variant = getInitialVariant()
  const colorScheme = getInitialColorScheme()
  currentThemeSeed.value = seed
  currentPaletteVariant.value = variant
  currentColorScheme.value = colorScheme
  resolvedIsDark.value = resolveColorSchemeIsDark(colorScheme)

  ensureSystemColorSchemeListener()

  // Initial preset application
  applyTheme(seed, variant, resolvedIsDark.value)

  // Query Linux Matugen support
  try {
    interface MatugenStatusResponse {
      supported: boolean
      available: boolean
      active_path?: string
      colors?: Record<string, string>
    }
    const status = await tauriInvoke<MatugenStatusResponse>('get_matugen_status', {
      dark: resolvedIsDark.value,
    })
    if (status && status.supported) {
      isMatugenSupported.value = true
      matugenSource.value = status.active_path || null
      matugenColors.value = status.colors || null

      const savedMode = typeof localStorage !== 'undefined' ? localStorage.getItem(THEME_MODE_STORAGE_KEY) : null
      // If user selected matugen or this is first run on Linux with available matugen colors, enable dynamic theming
      const shouldActivate = savedMode === 'matugen' || (savedMode === null && status.available)
      if (shouldActivate && status.colors) {
        isMatugenActive.value = true
        applyMatugenColorsOrSeed(status.colors)
      }

      // Wire live wallpaper / color change listener (re-fetch for active light/dark mode)
      Events.On('matugen:colors-changed', async (event: { data: Record<string, string> }) => {
        if (!event || !event.data) return
        const reqSeq = ++matugenRequestSeq
        try {
          const modeColors = await tauriInvoke<Record<string, string>>('get_matugen_colors', {
            dark: resolvedIsDark.value,
          })
          if (reqSeq !== matugenRequestSeq) return
          if (modeColors && Object.keys(modeColors).length > 0) {
            matugenColors.value = modeColors
            if (isMatugenActive.value) {
              applyMatugenColorsOrSeed(modeColors)
            }
            return
          }
        } catch {
          if (reqSeq !== matugenRequestSeq) return
          // Fall through to event.data
        }
        if (reqSeq !== matugenRequestSeq) return
        matugenColors.value = event.data
        if (isMatugenActive.value) {
          applyMatugenColorsOrSeed(event.data)
        }
      })
    }
  } catch (e) {
    console.debug('Matugen dynamic theme not active:', e)
  }
}
