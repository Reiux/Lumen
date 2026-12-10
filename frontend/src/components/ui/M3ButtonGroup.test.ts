import { describe, expect, it } from 'vitest'
import { nextTick } from 'vue'
import { mount } from '@vue/test-utils'
import M3ButtonGroup from './M3ButtonGroup.vue'
import M3Button from './M3Button.vue'
import buttonGroupSource from './M3ButtonGroup.vue?raw'

describe('M3ButtonGroup', () => {
  it('marks row-first and row-last per visual row when wrapped', async () => {
    const wrapper = mount(
      {
        components: { M3ButtonGroup, M3Button },
        template: `
          <M3ButtonGroup :connected="true" class="flex-wrap">
            <M3Button size="s">One</M3Button>
            <M3Button size="s">Two</M3Button>
            <M3Button size="s">Three</M3Button>
          </M3ButtonGroup>
        `,
      },
      { attachTo: document.body },
    )
    const buttons = wrapper.findAll('.m3e-btn')
    expect(buttons).toHaveLength(3)

    // Mock multi-row offsetTop layout (row 1: 0, 0; row 2: 46)
    const tops = [0, 0, 46]
    buttons.forEach((b, idx) => {
      Object.defineProperty(b.element, 'offsetWidth', { configurable: true, value: 90 })
      Object.defineProperty(b.element, 'offsetHeight', { configurable: true, value: 40 })
      Object.defineProperty(b.element, 'offsetTop', { configurable: true, value: tops[idx] })
    })

    // Trigger measurement via class mutation
    wrapper.find('.m3e-button-group').element.classList.add('test-remeasure')
    await new Promise((r) => setTimeout(r, 30))
    await nextTick()

    expect(wrapper.find('.m3e-button-group').classes()).toContain('is-wrapped')
    expect(buttons[0].attributes('data-row-first')).toBe('true')
    expect(buttons[0].attributes('data-row-last')).toBeUndefined()
    expect(buttons[1].attributes('data-row-first')).toBeUndefined()
    expect(buttons[1].attributes('data-row-last')).toBe('true')
    // Solo button on second row gets both ends rounded
    expect(buttons[2].attributes('data-row-first')).toBe('true')
    expect(buttons[2].attributes('data-row-last')).toBe('true')

    wrapper.unmount()
  })

  it('implements M3E Bump & React neighbor flex for both .flex-1 and intrinsic-width unwrapped groups', async () => {
    expect(buttonGroupSource).toContain('flex-grow: 1.15')
    expect(buttonGroupSource).toContain('flex-grow: 1.08')
    expect(buttonGroupSource).toContain('flex-grow: 0.94')
    expect(buttonGroupSource).toContain('padding-inline: calc(var(--m3e-btn-pad-x, 16px) + 4px)')
    expect(buttonGroupSource).toContain('transform: scaleX(1.03) scaleY(0.98)')
    expect(buttonGroupSource).toContain('transform: translateX(-2px) scaleX(0.97)')
    expect(buttonGroupSource).toContain('transform: translateX(2px) scaleX(0.97)')
    expect(buttonGroupSource).toContain('@media (prefers-reduced-motion: reduce)')

    const wrapper = mount({
      components: { M3ButtonGroup, M3Button },
      template: `
        <M3ButtonGroup>
          <M3Button size="s">First</M3Button>
          <M3Button size="s">Second</M3Button>
          <M3Button size="s">Third</M3Button>
        </M3ButtonGroup>
      `,
    })
    const buttons = wrapper.findAll('.m3e-btn')
    expect(buttons).toHaveLength(3)

    await buttons[1].trigger('pointerdown')
    expect(buttons[1].classes()).toContain('m3e-btn--pressed')

    await buttons[1].trigger('pointerleave')
    expect(buttons[1].classes()).not.toContain('m3e-btn--pressed')

    wrapper.unmount()
  })
})

