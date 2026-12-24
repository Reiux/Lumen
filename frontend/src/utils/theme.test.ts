import { beforeEach, describe, expect, it, vi } from 'vitest'
import { hexToRgb, rgbToHct } from '@materialwebunofficial/md3e-web'

function hexRelativeLuminance(hex: string): number {
  const { r, g, b } = hexToRgb(hex)
  const linearize = (c: number) => {
    const s = c / 255
    return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4)
  }
  return 0.2126 * linearize(r) + 0.7152 * linearize(g) + 0.0722 * linearize(b)
}

function contrastRatio(hexA: string, hexB: string): number {
  const lumA = hexRelativeLuminance(hexA)
  const lumB = hexRelativeLuminance(hexB)
  const lighter = Math.max(lumA, lumB)
  const darker = Math.min(lumA, lumB)
  return (lighter + 0.05) / (darker + 0.05)
}

describe('theme.ts M3E harmonization & defaults', () => {
  beforeEach(() => {
    localStorage.clear()
    document.documentElement.removeAttribute('style')
    vi.resetModules()
  })

  it('defaults palette variant to expressive when localStorage has no saved variant', async () => {
    const { currentPaletteVariant } = await import('./theme')
    expect(currentPaletteVariant.value).toBe('expressive')
  })

  it('sets harmonized success and warning tokens that vary across seeds', async () => {
    const { applyTheme } = await import('./theme')
    const root = document.documentElement

    applyTheme('#00639B', 'expressive', true)
    const azureSuccess = root.style.getPropertyValue('--md-sys-color-success').trim()
    const azureWarning = root.style.getPropertyValue('--md-sys-color-warning').trim()
    const azureSuccessContainer = root.style.getPropertyValue('--md-sys-color-success-container').trim()
    const azureWarningContainer = root.style.getPropertyValue('--md-sys-color-warning-container').trim()

    expect(azureSuccess).toMatch(/^#[0-9a-fA-F]{6}$/)
    expect(azureWarning).toMatch(/^#[0-9a-fA-F]{6}$/)
    expect(azureSuccessContainer).toMatch(/^#[0-9a-fA-F]{6}$/)
    expect(azureWarningContainer).toMatch(/^#[0-9a-fA-F]{6}$/)

    applyTheme('#9C4332', 'expressive', true)
    const coralSuccess = root.style.getPropertyValue('--md-sys-color-success').trim()
    const coralWarning = root.style.getPropertyValue('--md-sys-color-warning').trim()

    expect(coralSuccess).not.toBe(azureSuccess)

    applyTheme('#006C4C', 'expressive', true)
    const forestWarning = root.style.getPropertyValue('--md-sys-color-warning').trim()
    expect(coralWarning).not.toBe(forestWarning)

    const azureSuccessHct = rgbToHct(...Object.values(hexToRgb(azureSuccess)) as [number, number, number])
    const coralSuccessHct = rgbToHct(...Object.values(hexToRgb(coralSuccess)) as [number, number, number])
    expect(Math.abs(azureSuccessHct.hue - coralSuccessHct.hue)).toBeGreaterThan(10)

    const coralWarningHct = rgbToHct(...Object.values(hexToRgb(coralWarning)) as [number, number, number])
    const forestWarningHct = rgbToHct(...Object.values(hexToRgb(forestWarning)) as [number, number, number])
    expect(Math.abs(coralWarningHct.hue - forestWarningHct.hue)).toBeGreaterThan(10)
  })

  it('produces accessible Light & Dark mode tone pairings for harmonized semantic tokens', async () => {
    const { applyTheme } = await import('./theme')
    const root = document.documentElement

    applyTheme('#00639B', 'expressive', false)
    const lightSuccess = root.style.getPropertyValue('--md-sys-color-success').trim()
    const lightOnSuccess = root.style.getPropertyValue('--md-sys-color-on-success').trim()
    const lightSuccessContainer = root.style.getPropertyValue('--md-sys-color-success-container').trim()
    const lightOnSuccessContainer = root.style.getPropertyValue('--md-sys-color-on-success-container').trim()
    const lightWarning = root.style.getPropertyValue('--md-sys-color-warning').trim()
    const lightOnWarning = root.style.getPropertyValue('--md-sys-color-on-warning').trim()
    const lightWarningContainer = root.style.getPropertyValue('--md-sys-color-warning-container').trim()
    const lightOnWarningContainer = root.style.getPropertyValue('--md-sys-color-on-warning-container').trim()

    expect(root.style.getPropertyValue('--success').trim()).toBe(lightSuccess)
    expect(root.style.getPropertyValue('--success-foreground').trim()).toBe(lightOnSuccess)

    expect(contrastRatio(lightSuccess, lightOnSuccess)).toBeGreaterThanOrEqual(4.5)
    expect(contrastRatio(lightSuccessContainer, lightOnSuccessContainer)).toBeGreaterThanOrEqual(4.5)
    expect(contrastRatio(lightWarning, lightOnWarning)).toBeGreaterThanOrEqual(4.5)
    expect(contrastRatio(lightWarningContainer, lightOnWarningContainer)).toBeGreaterThanOrEqual(4.5)

    applyTheme('#00639B', 'expressive', true)
    const darkSuccess = root.style.getPropertyValue('--md-sys-color-success').trim()
    const darkOnSuccess = root.style.getPropertyValue('--md-sys-color-on-success').trim()
    const darkSuccessContainer = root.style.getPropertyValue('--md-sys-color-success-container').trim()
    const darkOnSuccessContainer = root.style.getPropertyValue('--md-sys-color-on-success-container').trim()
    const darkWarning = root.style.getPropertyValue('--md-sys-color-warning').trim()
    const darkOnWarning = root.style.getPropertyValue('--md-sys-color-on-warning').trim()
    const darkWarningContainer = root.style.getPropertyValue('--md-sys-color-warning-container').trim()
    const darkOnWarningContainer = root.style.getPropertyValue('--md-sys-color-on-warning-container').trim()

    expect(darkSuccess).not.toBe(lightSuccess)
    expect(darkWarning).not.toBe(lightWarning)
    expect(root.style.getPropertyValue('--success').trim()).toBe(darkSuccess)
    expect(root.style.getPropertyValue('--success-foreground').trim()).toBe(darkOnSuccess)

    expect(contrastRatio(darkSuccess, darkOnSuccess)).toBeGreaterThanOrEqual(4.5)
    expect(contrastRatio(darkSuccessContainer, darkOnSuccessContainer)).toBeGreaterThanOrEqual(4.5)
    expect(contrastRatio(darkWarning, darkOnWarning)).toBeGreaterThanOrEqual(4.5)
    expect(contrastRatio(darkWarningContainer, darkOnWarningContainer)).toBeGreaterThanOrEqual(4.5)
  })

  it('harmonizes semantic tokens inside applyMatugenPalette as well', async () => {
    const { applyMatugenPalette } = await import('./theme')
    const root = document.documentElement

    applyMatugenPalette({
      surface: '#111418',
      on_surface: '#e2e2e6',
      primary: '#9C4332',
      on_primary: '#ffffff',
    })

    const matugenSuccess = root.style.getPropertyValue('--md-sys-color-success').trim()
    const matugenWarning = root.style.getPropertyValue('--md-sys-color-warning').trim()
    expect(matugenSuccess).toMatch(/^#[0-9a-fA-F]{6}$/)
    expect(matugenWarning).toMatch(/^#[0-9a-fA-F]{6}$/)
    expect(root.style.getPropertyValue('--success').trim()).toBe(matugenSuccess)
  })

  it('sets high-contrast M3 inverse-surface / inverse-on-surface tokens in both Dark and Light modes', async () => {
    const { applyTheme } = await import('./theme')
    const root = document.documentElement

    applyTheme('#00639B', 'expressive', true)
    const darkInvSurface = root.style.getPropertyValue('--md-sys-color-inverse-surface').trim()
    const darkInvOnSurface = root.style.getPropertyValue('--md-sys-color-inverse-on-surface').trim()
    expect(hexRelativeLuminance(darkInvSurface)).toBeGreaterThan(0.6)
    expect(hexRelativeLuminance(darkInvOnSurface)).toBeLessThan(0.1)
    expect(contrastRatio(darkInvSurface, darkInvOnSurface)).toBeGreaterThanOrEqual(7)

    applyTheme('#00639B', 'expressive', false)
    const lightInvSurface = root.style.getPropertyValue('--md-sys-color-inverse-surface').trim()
    const lightInvOnSurface = root.style.getPropertyValue('--md-sys-color-inverse-on-surface').trim()
    expect(hexRelativeLuminance(lightInvSurface)).toBeLessThan(0.1)
    expect(hexRelativeLuminance(lightInvOnSurface)).toBeGreaterThan(0.7)
    expect(contrastRatio(lightInvSurface, lightInvOnSurface)).toBeGreaterThanOrEqual(7)
  })

  it('reverts matugen state when get_matugen_colors rejects and ignores stale colors-changed events', async () => {
    const eventHandlers = new Map<string, Array<(ev: { data: Record<string, string> }) => unknown>>()
    let resolveStale: (val: Record<string, string>) => void = () => {}

    const mockInvoke = vi.fn<(cmd: string) => Promise<unknown>>((cmd: string) => {
      if (cmd === 'get_matugen_status') {
        return Promise.resolve({
          supported: true,
          available: false,
          colors: {},
        })
      }
      if (cmd === 'get_matugen_colors') {
        return Promise.reject(new Error('matugen unavailable'))
      }
      return Promise.resolve(null)
    })

    vi.doMock('../tauri-compat/wails-runtime', () => ({
      hasTauri: () => true,
      tauriInvoke: mockInvoke,
      Events: {
        On: (name: string, cb: (ev: { data: Record<string, string> }) => unknown) => {
          const list = eventHandlers.get(name) ?? []
          list.push(cb)
          eventHandlers.set(name, list)
          return () => {}
        },
        Emit: vi.fn(),
      },
    }))

    const { initTheme, isMatugenActive, matugenColors, setMatugenEnabled } = await import('./theme')
    await initTheme()

    await expect(setMatugenEnabled(true)).resolves.toBeUndefined()
    expect(isMatugenActive.value).toBe(false)
    expect(localStorage.getItem('lumen_theme_mode')).toBe('preset')

    // Now test race: colors-changed fetch hangs while user disables matugen
    mockInvoke.mockImplementation((cmd: string) => {
      if (cmd === 'get_matugen_colors') {
        return new Promise<Record<string, string>>((resolve) => {
          resolveStale = resolve
        })
      }
      return Promise.resolve(null)
    })

    const listener = eventHandlers.get('matugen:colors-changed')?.[0]
    expect(listener).toBeDefined()
    const stalePromise = listener!({ data: { primary: '#ff0000' } })
    await setMatugenEnabled(false)
    resolveStale({ primary: '#00ff00', surface: '#111111' })
    await stalePromise

    expect(matugenColors.value?.primary).not.toBe('#00ff00')
    vi.doUnmock('../tauri-compat/wails-runtime')
  })
})
