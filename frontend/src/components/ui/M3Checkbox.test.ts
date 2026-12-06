import { describe, expect, it } from 'vitest'
import { nextTick } from 'vue'
import { mount } from '@vue/test-utils'
import M3Checkbox from './M3Checkbox.vue'
import checkboxSource from './M3Checkbox.vue?raw'

describe('M3Checkbox', () => {
  it('syncs checked and indeterminate properties reactively and guarantees >=48x48 touch target', async () => {
    const wrapper = mount(M3Checkbox, {
      props: {
        modelValue: false,
        indeterminate: true,
        error: true,
        ariaLabel: 'Select all photos',
        id: 'select-all-chk',
      },
    })

    const el = wrapper.find('md-checkbox')
    expect(el.exists()).toBe(true)
    expect(el.attributes('id')).toBe('select-all-chk')
    expect(el.attributes('aria-label')).toBe('Select all photos')
    expect(el.attributes('error')).toBeDefined()
    expect(el.attributes('indeterminate')).toBeDefined()
    expect((el.element as unknown as { checked: boolean }).checked).toBe(false)
    expect((el.element as unknown as { indeterminate: boolean }).indeterminate).toBe(true)

    await wrapper.setProps({ modelValue: true, indeterminate: false })
    await nextTick()
    expect((el.element as unknown as { checked: boolean }).checked).toBe(true)
    expect((el.element as unknown as { indeterminate: boolean }).indeterminate).toBe(false)
    expect(el.attributes('checked')).toBeDefined()

    expect(checkboxSource).toContain('min-width: 48px')
    expect(checkboxSource).toContain('min-height: 48px')

    wrapper.unmount()
  })

  it('handles both jsdom clicks and native md-checkbox change events', async () => {
    const wrapper = mount(M3Checkbox, {
      props: {
        modelValue: false,
      },
    })

    const el = wrapper.find('md-checkbox')
    await el.trigger('click')
    expect(wrapper.emitted('update:modelValue')?.[0]).toEqual([true])
    expect(wrapper.emitted('change')?.[0]).toEqual([true])

    el.element.dispatchEvent(new CustomEvent('change', { detail: { checked: false } }))
    expect(wrapper.emitted('update:modelValue')?.[1]).toEqual([false])
    expect(wrapper.emitted('change')?.[1]).toEqual([false])

    wrapper.unmount()
  })

  it('does not emit when disabled', async () => {
    const wrapper = mount(M3Checkbox, {
      props: {
        modelValue: false,
        disabled: true,
      },
    })

    const el = wrapper.find('md-checkbox')
    await el.trigger('click')
    expect(wrapper.emitted('update:modelValue')).toBeUndefined()
    expect(wrapper.emitted('change')).toBeUndefined()

    wrapper.unmount()
  })
})
