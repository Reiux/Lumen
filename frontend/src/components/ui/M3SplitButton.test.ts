import { describe, expect, it } from 'vitest'
import { mount } from '@vue/test-utils'
import M3SplitButton from './M3SplitButton.vue'

describe('M3SplitButton', () => {
  it('forwards variant, size, label, icon, menuLabel, and serialized items to md-split-button', () => {
    const wrapper = mount(M3SplitButton, {
      props: {
        variant: 'tonal',
        size: 'm',
        label: 'Upload files',
        icon: 'upload_file',
        menuLabel: 'More upload choices',
        items: [
          { label: 'Upload folder', icon: 'create_new_folder', value: 'folder' },
          { label: 'Import URL', icon: 'link', disabled: true, value: 'url' },
        ],
      },
    })

    const el = wrapper.find('md-split-button')
    expect(el.exists()).toBe(true)
    expect(el.attributes('variant')).toBe('tonal')
    expect(el.attributes('size')).toBe('m')
    expect(el.attributes('label')).toBe('Upload files')
    expect(el.attributes('icon')).toBe('upload_file')
    expect(el.attributes('menu-label')).toBe('More upload choices')

    const parsed = JSON.parse(el.attributes('items') || '[]')
    expect(parsed).toHaveLength(2)
    expect(parsed[0]).toMatchObject({ icon: 'create_new_folder', label: 'Upload folder', disabled: false })
    expect(parsed[1]).toMatchObject({ icon: 'link', label: 'Import URL', disabled: true })

    wrapper.unmount()
  })

  it('emits action and menuSelect for both fallback controls and native custom events', async () => {
    const wrapper = mount(M3SplitButton, {
      props: {
        label: 'Upload files',
        items: [
          { label: 'Upload folder', icon: 'create_new_folder', value: 'folder' },
          { label: 'Disabled item', disabled: true, value: 'noop' },
        ],
      },
    })

    await wrapper.find('.m3e-split-button__lead').trigger('click')
    expect(wrapper.emitted('action')?.[0]).toEqual([{ label: 'Upload files' }])

    await wrapper.find('.m3e-split-button__trail').trigger('click')
    expect(wrapper.find('[role="menu"]').exists()).toBe(true)

    const menuItems = wrapper.findAll('[role="menuitem"]')
    expect(menuItems).toHaveLength(2)
    await menuItems[0].trigger('click')
    expect(wrapper.emitted('menuSelect')?.[0]).toEqual([
      {
        index: 0,
        label: 'Upload folder',
        value: 'folder',
        item: { label: 'Upload folder', icon: 'create_new_folder', value: 'folder' },
      },
    ])
    expect(wrapper.find('[role="menu"]').exists()).toBe(false)

    // Native custom events
    const el = wrapper.find('md-split-button')
    el.element.dispatchEvent(new CustomEvent('action', { detail: { label: 'Upload files' } }))
    expect(wrapper.emitted('action')?.[1]).toEqual([{ label: 'Upload files' }])

    el.element.dispatchEvent(new CustomEvent('menu-select', { detail: { index: 0, label: 'Upload folder' } }))
    expect(wrapper.emitted('menuSelect')?.[1]).toEqual([
      {
        index: 0,
        label: 'Upload folder',
        value: 'folder',
        item: { label: 'Upload folder', icon: 'create_new_folder', value: 'folder' },
      },
    ])

    wrapper.unmount()
  })

  it('applies destructive CSS color overrides when destructive is true', () => {
    const wrapper = mount(M3SplitButton, {
      props: {
        label: 'Delete',
        variant: 'filled',
        destructive: true,
        items: [{ label: 'Delete permanently' }],
      },
    })

    const el = wrapper.find('md-split-button')
    expect(el.classes()).toContain('is-destructive')
    expect(el.attributes('style')).toContain('var(--md-sys-color-error)')
    wrapper.unmount()
  })
})
