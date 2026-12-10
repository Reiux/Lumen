import { describe, expect, it } from 'vitest'
import { nextTick } from 'vue'
import { mount } from '@vue/test-utils'
import M3Slider from './M3Slider.vue'

describe('M3Slider', () => {
  it('applies m3e-slider--no-stops when stops is false and formats tooltip via valueFormatter', async () => {
    const formatter = (val: number) => (val === 0 ? 'Unlimited' : `${val} MB/s`)
    const wrapper = mount(M3Slider, {
      props: {
        modelValue: 0,
        min: 0,
        max: 5,
        step: 1,
        stops: false,
        labeled: true,
        valueFormatter: formatter,
      },
    })

    const el = wrapper.find('md-slider')
    expect(el.classes()).toContain('m3e-slider--no-stops')

    // Simulate shadow DOM tooltip & slider-root inside md-slider
    const shadow = el.element.attachShadow({ mode: 'open' })
    const sliderRoot = document.createElement('div')
    sliderRoot.className = 'slider-root'
    const thumb = document.createElement('div')
    thumb.className = 'thumb'
    const tooltip = document.createElement('span')
    tooltip.className = 'tooltip'
    tooltip.textContent = '0'
    thumb.appendChild(tooltip)
    sliderRoot.appendChild(thumb)
    shadow.appendChild(sliderRoot)

    await wrapper.setProps({ modelValue: 3 })
    await nextTick()

    expect(tooltip.textContent).toBe('3 MB/s')
    expect(sliderRoot.getAttribute('aria-valuetext')).toBe('3 MB/s')

    wrapper.unmount()
  })
})
