import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import M3Shape, { normalizeShapeName } from './M3Shape.vue'

describe('M3Shape', () => {
  it('normalizes friendly cookie/clover/ghostish aliases to canonical md3e-web names', () => {
    expect(normalizeShapeName('cookie-4-sided')).toBe('4-sided-cookie')
    expect(normalizeShapeName('cookie-6-sided')).toBe('6-sided-cookie')
    expect(normalizeShapeName('cookie-7-sided')).toBe('7-sided-cookie')
    expect(normalizeShapeName('cookie-9-sided')).toBe('9-sided-cookie')
    expect(normalizeShapeName('cookie-12-sided')).toBe('12-sided-cookie')
    expect(normalizeShapeName('clover-4-leaf')).toBe('4-leaf-clover')
    expect(normalizeShapeName('clover-8-leaf')).toBe('8-leaf-clover')
    expect(normalizeShapeName('ghostish')).toBe('ghost-ish')
    expect(normalizeShapeName('sunny')).toBe('sunny')
    expect(normalizeShapeName('hexagon')).toBe('hexagon')
  })

  it('renders md-shape background layer with paired container/on-container tone colors and slotted content', () => {
    const wrapper = mount(M3Shape, {
      props: {
        name: 'cookie-9-sided',
        size: 56,
        tone: 'success',
        ariaLabel: 'Upload complete',
      },
      slots: {
        default: '<span class="slot-icon">check</span>',
      },
    })

    expect(wrapper.attributes('role')).toBe('img')
    expect(wrapper.attributes('aria-label')).toBe('Upload complete')
    expect(wrapper.attributes('style')).toContain('width: 56px')
    expect(wrapper.attributes('style')).toContain('height: 56px')
    expect(wrapper.attributes('style')).toContain('var(--md-sys-color-on-success-container)')

    const mdShape = wrapper.find('md-shape')
    expect(mdShape.exists()).toBe(true)
    expect(mdShape.attributes('name')).toBe('9-sided-cookie')
    expect(mdShape.attributes('size')).toBe('56px')
    expect(mdShape.attributes('color')).toBe('var(--md-sys-color-success-container)')
    expect(mdShape.attributes('mask')).toBeUndefined()

    expect(wrapper.find('.m3-shape__content .slot-icon').text()).toBe('check')
    wrapper.unmount()
  })

  it('morphs to hoverName when interactive and hovered', async () => {
    const wrapper = mount(M3Shape, {
      props: {
        name: 'cookie-6-sided',
        hoverName: 'very-sunny',
        size: '3.5rem',
        interactive: true,
      },
    })

    const mdShape = wrapper.find('md-shape')
    expect(mdShape.attributes('name')).toBe('6-sided-cookie')
    expect(mdShape.attributes('size')).toBe('3.5rem')

    await wrapper.trigger('mouseenter')
    expect(mdShape.attributes('name')).toBe('very-sunny')

    await wrapper.trigger('mouseleave')
    expect(mdShape.attributes('name')).toBe('6-sided-cookie')

    wrapper.unmount()
  })

  it('renders slotted media directly inside md-shape when mask is true', () => {
    const wrapper = mount(M3Shape, {
      props: {
        name: 'clover-4-leaf',
        size: 64,
        mask: true,
        ariaLabel: 'User avatar',
      },
      slots: {
        default: '<img src="/avatar.png" alt="Avatar" />',
      },
    })

    const mdShape = wrapper.find('md-shape')
    expect(mdShape.exists()).toBe(true)
    expect(mdShape.attributes('name')).toBe('4-leaf-clover')
    expect(mdShape.attributes('mask')).toBeDefined()
    expect(mdShape.attributes('aria-label')).toBe('User avatar')
    expect(mdShape.find('img').exists()).toBe(true)
    wrapper.unmount()
  })
})
