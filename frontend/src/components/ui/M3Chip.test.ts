import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import M3Chip from './M3Chip.vue'

describe('M3Chip', () => {
  it('forwards expressive filter chip attributes and handles toggle selection', async () => {
    const wrapper = mount(M3Chip, {
      props: {
        variant: 'filter',
        selected: false,
        label: 'Failed',
        icon: 'error',
      },
    })

    const el = wrapper.find('md-chip')
    expect(el.exists()).toBe(true)
    expect(el.attributes('variant')).toBe('filter')
    expect(el.attributes('expressive')).toBe('true')
    expect(el.attributes('label')).toBe('Failed')
    expect(el.attributes('icon')).toBe('error')

    await el.trigger('click')
    expect(wrapper.emitted('click')).toHaveLength(1)
    expect(wrapper.emitted('update:selected')?.[0]).toEqual([true])
    expect(wrapper.emitted('change')?.[0]).toEqual([true])

    el.element.dispatchEvent(new CustomEvent('change', { detail: { selected: false } }))
    expect(wrapper.emitted('update:selected')?.[1]).toEqual([false])

    wrapper.unmount()
  })

  it('prevents native DOM self-removal on remove event and emits remove to parent', () => {
    const wrapper = mount(M3Chip, {
      props: {
        variant: 'input',
        label: 'Vacation',
        removable: true,
      },
    })

    const el = wrapper.find('md-chip')
    const removeEvent = new CustomEvent('remove', { cancelable: true })
    el.element.dispatchEvent(removeEvent)

    expect(removeEvent.defaultPrevented).toBe(true)
    expect(wrapper.emitted('remove')).toHaveLength(1)
    expect(wrapper.find('md-chip').exists()).toBe(true)

    wrapper.unmount()
  })

  it('supports slotted label and suppresses interactions when disabled', async () => {
    const wrapper = mount(M3Chip, {
      props: {
        variant: 'assist',
        disabled: true,
      },
      slots: {
        default: 'Open folder',
      },
    })

    const el = wrapper.find('md-chip')
    expect(el.text()).toContain('Open folder')
    await el.trigger('click')
    expect(wrapper.emitted('click')).toBeUndefined()

    wrapper.unmount()
  })
})
