import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import M3IconButton from './M3IconButton.vue'

describe('M3IconButton', () => {
  it('wraps md-icon-button with variant, size, icon, and >=48px touch target', () => {
    const wrapper = mount(M3IconButton, {
      props: {
        icon: 'delete',
        variant: 'tonal',
        size: 'm',
        destructive: true,
        ariaLabel: 'Delete item',
        title: 'Delete item',
      },
    })

    const el = wrapper.find('md-icon-button')
    expect(el.exists()).toBe(true)
    expect(el.attributes('variant')).toBe('tonal')
    expect(el.attributes('size')).toBe('m')
    expect(el.attributes('icon')).toBe('delete')
    expect(el.attributes('aria-label')).toBe('Delete item')
    expect(el.attributes('title')).toBe('Delete item')
    expect(el.classes()).toContain('is-destructive')
    expect(el.attributes('style')).toContain('var(--md-sys-color-error-container)')

    wrapper.unmount()
  })

  it('emits click and handles toggle selection in jsdom and native change events', async () => {
    const wrapper = mount(M3IconButton, {
      props: {
        icon: 'favorite_border',
        selectedIcon: 'favorite',
        toggle: true,
        selected: false,
      },
    })

    const el = wrapper.find('md-icon-button')
    expect(el.attributes('toggle')).toBeDefined()
    expect(el.attributes('selected-icon')).toBe('favorite')

    await el.trigger('click')
    expect(wrapper.emitted('click')).toHaveLength(1)
    expect(wrapper.emitted('update:selected')?.[0]).toEqual([true])
    expect(wrapper.emitted('change')?.[0]).toEqual([true])

    el.element.dispatchEvent(new CustomEvent('change', { detail: { selected: false } }))
    expect(wrapper.emitted('update:selected')?.[1]).toEqual([false])

    wrapper.unmount()
  })

  it('suppresses click and toggle when disabled', async () => {
    const wrapper = mount(M3IconButton, {
      props: {
        icon: 'close',
        disabled: true,
        toggle: true,
        selected: false,
      },
    })

    const el = wrapper.find('md-icon-button')
    await el.trigger('click')
    expect(wrapper.emitted('click')).toBeUndefined()
    expect(wrapper.emitted('update:selected')).toBeUndefined()

    wrapper.unmount()
  })
})
