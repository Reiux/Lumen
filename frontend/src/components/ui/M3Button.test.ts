import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import M3Button from './M3Button.vue'
import buttonSource from './M3Button.vue?raw'
import buttonGroupSource from './M3ButtonGroup.vue?raw'

function extractSizeRule(source: string, sizeClass: string): string {
  const escaped = sizeClass.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const match = source.match(new RegExp(`\\.${escaped}\\s*\\{([^}]*)\\}`))
  if (!match) {
    throw new Error(`Missing CSS rule for .${sizeClass}`)
  }
  return match[1]
}

function parsePxVar(ruleBody: string, propName: string): number {
  const escaped = propName.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  const match = ruleBody.match(
    new RegExp(`${escaped}\\s*:\\s*(?:var\\([^,]+,\\s*)?(\\d+(?:\\.\\d+)?)px\\)?\\s*;`),
  )
  if (!match) {
    throw new Error(`Could not parse px value for ${propName} in rule:\n${ruleBody}`)
  }
  return Number(match[1])
}

function fastSpatialPeakOvershoot(): number {
  // --md-sys-motion-easing-fast-spatial: cubic-bezier(0.42, 1.67, 0.21, 0.90)
  const y1 = 1.67
  const y2 = 0.9
  let peak = 1
  for (let i = 0; i <= 1000; i += 1) {
    const t = i / 1000
    const oneMinusT = 1 - t
    const y =
      3 * oneMinusT * oneMinusT * t * y1 +
      3 * oneMinusT * t * t * y2 +
      t * t * t
    if (y > peak) peak = y
  }
  return peak
}

describe('M3Button border-radius spring safety', () => {
  it('does not use 9999px or --md-sys-shape-corner-full in M3Button or M3ButtonGroup', () => {
    expect(buttonSource).not.toContain('9999px')
    expect(buttonSource).not.toContain('--md-sys-shape-corner-full')
    expect(buttonGroupSource).not.toContain('9999px')
    expect(buttonGroupSource).not.toContain('--md-sys-shape-corner-full')
  })

  it('sets exact half-height --m3e-btn-round-radius per size and stays > 0px at fast-spatial peak overshoot', () => {
    const sizes = ['xs', 's', 'm', 'l', 'xl'] as const
    const peak = fastSpatialPeakOvershoot()
    expect(peak).toBeGreaterThan(1.09)

    for (const size of sizes) {
      const rule = extractSizeRule(buttonSource, `m3e-btn--${size}`)
      const height = parsePxVar(rule, 'height')
      const roundRadius = parsePxVar(rule, '--m3e-btn-round-radius')
      const squareRadius = parsePxVar(rule, '--m3e-btn-square-radius')
      const pressedRadius = parsePxVar(rule, '--m3e-btn-pressed-radius')

      expect(roundRadius).toBe(height / 2)

      const squareAtPeak = roundRadius + (squareRadius - roundRadius) * peak
      const pressedAtPeak = roundRadius + (pressedRadius - roundRadius) * peak
      expect(squareAtPeak).toBeGreaterThan(0)
      expect(pressedAtPeak).toBeGreaterThan(0)
    }
  })

  it('renders expected size, toggle, selected, and pressed classes', async () => {
    const wrapper = mount(M3Button, {
      props: {
        size: 'm',
        toggle: true,
        selected: true,
      },
      slots: {
        default: 'Action',
      },
    })

    const btn = wrapper.find('button')
    expect(btn.classes()).toContain('m3e-btn')
    expect(btn.classes()).toContain('m3e-btn--m')
    expect(btn.classes()).toContain('m3e-btn--toggle')
    expect(btn.classes()).toContain('m3e-btn--selected')
    expect(btn.classes()).toContain('m3e-btn--tonal')
    expect(btn.attributes('aria-pressed')).toBe('true')

    await btn.trigger('pointerdown')
    expect(btn.classes()).toContain('m3e-btn--pressed')

    await btn.trigger('pointerleave')
    expect(btn.classes()).not.toContain('m3e-btn--pressed')

    wrapper.unmount()
  })

  it('scales icon size per M3E button size token (xs/s=20, m=24, l=32, xl=40)', () => {
    const expectedIconSizes = {
      xs: '20px',
      s: '20px',
      m: '24px',
      l: '32px',
      xl: '40px',
    } as const

    for (const [size, expectedPx] of Object.entries(expectedIconSizes)) {
      const wrapper = mount(M3Button, {
        props: {
          size: size as keyof typeof expectedIconSizes,
          icon: 'add',
          trailingIcon: 'arrow_forward',
        },
        slots: { default: 'Btn' },
      })
      const icons = wrapper.findAll('.m-icon')
      expect(icons).toHaveLength(2)
      expect(icons[0].attributes('style')).toContain(`font-size: ${expectedPx}`)
      expect(icons[1].attributes('style')).toContain(`font-size: ${expectedPx}`)
      wrapper.unmount()
    }
  })

  it('preserves filled variant when toggle is selected and defaults other variants to tonal', () => {
    const filledSelected = mount(M3Button, {
      props: { variant: 'filled', toggle: true, selected: true },
      slots: { default: 'Selected Filled' },
    })
    expect(filledSelected.find('button').classes()).toContain('m3e-btn--filled')
    expect(filledSelected.find('button').classes()).not.toContain('m3e-btn--tonal')
    filledSelected.unmount()

    const outlinedSelected = mount(M3Button, {
      props: { variant: 'outlined', toggle: true, selected: true },
      slots: { default: 'Selected Outlined' },
    })
    expect(outlinedSelected.find('button').classes()).toContain('m3e-btn--tonal')
    outlinedSelected.unmount()
  })

  it('includes square-toggle reversal and reduced-motion square press CSS rules', () => {
    expect(buttonSource).toContain('.m3e-btn--square.m3e-btn--toggle.m3e-btn--selected')
    expect(buttonSource).toMatch(
      /@media\s*\(prefers-reduced-motion:\s*reduce\)[\s\S]*\.m3e-btn--square[\s\S]*--m3e-btn-pressed-radius:\s*var\(--m3e-btn-square-radius\)/,
    )
  })
})
