import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import M3Select from './M3Select.vue'

const options = [
  { value: 'a', label: 'Option Alpha' },
  { value: 'b', label: 'Option Beta' },
  { value: 'c', label: 'Option Gamma' },
]

describe('M3Select', () => {
  it('renders current selection and toggles listbox on click', async () => {
    const wrapper = mount(M3Select, {
      props: {
        modelValue: 'b',
        options,
        ariaLabel: 'Choose option',
      },
      global: {
        stubs: {
          Teleport: true,
        },
      },
    })

    const trigger = wrapper.find('button[aria-haspopup="listbox"]')
    expect(trigger.text()).toContain('Option Beta')
    expect(trigger.attributes('aria-expanded')).toBe('false')

    await trigger.trigger('click')
    expect(trigger.attributes('aria-expanded')).toBe('true')
    const listbox = wrapper.find('[role="listbox"]')
    expect(listbox.exists()).toBe(true)

    const items = wrapper.findAll('[role="option"]')
    expect(items).toHaveLength(3)
    expect(items[1].attributes('aria-selected')).toBe('true')

    await items[2].trigger('click')
    expect(wrapper.emitted('update:modelValue')?.[0]).toEqual(['c'])
    expect(wrapper.emitted('change')?.[0]).toEqual(['c'])
    expect(wrapper.find('[role="listbox"]').exists()).toBe(false)

    wrapper.unmount()
  })

  it('supports keyboard navigation with ArrowDown, Enter, and Escape', async () => {
    const wrapper = mount(M3Select, {
      props: {
        modelValue: 'a',
        options,
        ariaLabel: 'Keyboard select',
      },
      global: {
        stubs: {
          Teleport: true,
        },
      },
    })

    const trigger = wrapper.find('button[aria-haspopup="listbox"]')
    await trigger.trigger('keydown', { key: 'ArrowDown' })
    const listbox = wrapper.find('[role="listbox"]')
    expect(listbox.exists()).toBe(true)

    await listbox.trigger('keydown', { key: 'ArrowDown' })
    await listbox.trigger('keydown', { key: 'Enter' })

    expect(wrapper.emitted('update:modelValue')?.[0]).toEqual(['b'])
    expect(wrapper.find('[role="listbox"]').exists()).toBe(false)

    await trigger.trigger('keydown', { key: 'Enter' })
    expect(wrapper.find('[role="listbox"]').exists()).toBe(true)
    await wrapper.find('[role="listbox"]').trigger('keydown', { key: 'Escape' })
    expect(wrapper.find('[role="listbox"]').exists()).toBe(false)

    wrapper.unmount()
  })
})
