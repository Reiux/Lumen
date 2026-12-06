import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import M3Fab from './M3Fab.vue'

describe('M3Fab', () => {
  it('forwards variant, color, size, icon, label, expanded, and lowered to md-fab', () => {
    const wrapper = mount(M3Fab, {
      props: {
        variant: 'extended',
        color: 'tertiary-container',
        size: 'medium',
        icon: 'upload',
        label: 'Upload photos',
        expanded: true,
        lowered: true,
        ariaLabel: 'Upload photos',
      },
    })

    const el = wrapper.find('md-fab')
    expect(el.exists()).toBe(true)
    expect(el.attributes('variant')).toBe('extended')
    expect(el.attributes('color')).toBe('tertiary-container')
    expect(el.attributes('size')).toBe('medium')
    expect(el.attributes('icon')).toBe('upload')
    expect(el.attributes('label')).toBe('Upload photos')
    expect(el.attributes('expanded')).toBeDefined()
    expect(el.attributes('lowered')).toBeDefined()
    expect(el.attributes('aria-label')).toBe('Upload photos')

    wrapper.unmount()
  })

  it('keeps extended FAB expanded by default when expanded prop is omitted', () => {
    const wrapper = mount(M3Fab, {
      props: {
        variant: 'extended',
        color: 'primary-container',
        icon: 'add',
        label: 'Add album',
      },
    })

    const el = wrapper.find('md-fab')
    expect(el.exists()).toBe(true)
    expect(el.attributes('variant')).toBe('extended')
    expect(el.attributes('label')).toBe('Add album')
    expect(el.attributes('expanded')).not.toBe('false')
    expect(el.attributes('expanded')).toBe('')

    wrapper.unmount()

    const collapsed = mount(M3Fab, {
      props: {
        variant: 'extended',
        icon: 'add',
        label: 'Add album',
        expanded: false,
      },
    })
    expect(collapsed.find('md-fab').attributes('expanded')).toBe('false')
    collapsed.unmount()
  })

  it('emits click when enabled and suppresses click when disabled', async () => {
    const enabled = mount(M3Fab, {
      props: {
        icon: 'add',
      },
    })
    await enabled.find('md-fab').trigger('click')
    expect(enabled.emitted('click')).toHaveLength(1)
    enabled.unmount()

    const disabled = mount(M3Fab, {
      props: {
        icon: 'add',
        disabled: true,
      },
    })
    await disabled.find('md-fab').trigger('click')
    expect(disabled.emitted('click')).toBeUndefined()
    disabled.unmount()
  })
})
