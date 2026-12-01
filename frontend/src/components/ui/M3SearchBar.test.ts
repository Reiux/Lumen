import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import M3SearchBar from './M3SearchBar.vue'
import searchBarSource from './M3SearchBar.vue?raw'

describe('M3SearchBar', () => {
  it('renders 56px pill by default and 48px when dense, with full-pill & surface-container-high tokens', () => {
    const standard = mount(M3SearchBar, {
      props: {
        modelValue: '',
        placeholder: 'Search activity',
        id: 'search-standard',
      },
    })

    const mdBar = standard.find('md-search-bar')
    expect(mdBar.exists()).toBe(true)
    expect(mdBar.classes()).not.toContain('is-dense')
    expect(standard.find('.m3e-search-bar__fallback').classes()).toContain('h-14')
    expect(standard.find('.m3e-search-bar__fallback').classes()).toContain('rounded-[var(--md-sys-shape-corner-full)]')
    expect(standard.find('.m3e-search-bar__fallback').classes()).toContain('bg-[var(--md-sys-color-surface-container-high)]')
    expect(standard.find('md-icon-button').exists()).toBe(false)
    standard.unmount()

    const compact = mount(M3SearchBar, {
      props: {
        modelValue: 'tokyo',
        dense: true,
        placeholder: 'Filter albums',
      },
    })
    expect(compact.find('md-search-bar').classes()).toContain('is-dense')
    expect(compact.find('.m3e-search-bar__fallback').classes()).toContain('h-12')
    expect(compact.find('md-icon-button').exists()).toBe(true)
    expect(compact.find('md-icon-button').attributes('icon')).toBe('close')
    expect(searchBarSource).toContain('height: 56px;')
    expect(searchBarSource).toContain('height: 48px;')
    compact.unmount()
  })

  it('emits update:modelValue, input, search, and clear cleanly via fallback input and native events', async () => {
    const wrapper = mount(M3SearchBar, {
      props: {
        modelValue: '',
        id: 'activity-search',
      },
    })

    const input = wrapper.find('#activity-search')
    expect(input.exists()).toBe(true)

    await input.setValue('vacation')
    expect(wrapper.emitted('update:modelValue')?.[0]).toEqual(['vacation'])
    expect(wrapper.emitted('input')?.[0]).toEqual(['vacation'])

    await wrapper.setProps({ modelValue: 'vacation' })
    await input.trigger('keydown', { key: 'Enter' })
    expect(wrapper.emitted('search')?.[0]).toEqual(['vacation'])

    const clearBtn = wrapper.find('md-icon-button')
    expect(clearBtn.exists()).toBe(true)
    await clearBtn.trigger('click')
    expect(wrapper.emitted('update:modelValue')?.slice(-1)[0]).toEqual([''])
    expect(wrapper.emitted('clear')).toHaveLength(1)

    // Native CustomEvent input & search forwarding
    const mdBar = wrapper.find('md-search-bar')
    mdBar.element.dispatchEvent(new CustomEvent('input', { detail: { value: 'raw' } }))
    expect(wrapper.emitted('update:modelValue')?.slice(-1)[0]).toEqual(['raw'])

    mdBar.element.dispatchEvent(new CustomEvent('search', { detail: { value: 'raw' } }))
    expect(wrapper.emitted('search')?.slice(-1)[0]).toEqual(['raw'])

    wrapper.unmount()
  })

  it('does not set suggestions or expanded attributes when used as an inline filter bar', () => {
    const wrapper = mount(M3SearchBar, {
      props: {
        modelValue: '',
      },
    })

    const mdBar = wrapper.find('md-search-bar')
    expect(mdBar.attributes('suggestions')).toBeUndefined()
    expect(mdBar.attributes('full-screen')).toBeUndefined()
    expect(mdBar.attributes('expanded')).toBeUndefined()
    wrapper.unmount()
  })
})
