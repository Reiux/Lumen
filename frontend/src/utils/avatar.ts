import { ref } from 'vue'
import { resolvedIsDark } from './theme'

export const nameUpdateCounter = ref(0)
export const avatarUpdateCounter = ref(0)

export function getEmailInitial(email: string): string {
  if (!email) return '?'
  return email.trim().charAt(0).toUpperCase()
}

export function getCustomDisplayName(email: string): string | null {
  void nameUpdateCounter.value
  if (!email) return null
  try {
    return localStorage.getItem(`lumen_name_${email.toLowerCase()}`) || null
  } catch {
    return null
  }
}

export function saveCustomDisplayName(email: string, name: string): boolean {
  if (!email) return false
  try {
    const trimmed = name.trim()
    if (trimmed) {
      localStorage.setItem(`lumen_name_${email.toLowerCase()}`, trimmed)
    } else {
      localStorage.removeItem(`lumen_name_${email.toLowerCase()}`)
    }
    nameUpdateCounter.value++
    return true
  } catch {
    return false
  }
}

export function displayNameFromEmail(email: string): string {
  void nameUpdateCounter.value
  if (!email) return 'Guest'
  const custom = getCustomDisplayName(email)
  if (custom) return custom
  const namePart = email.split('@')[0]
  if (!namePart) return email
  return namePart
    .split(/[._-]/)
    .filter(Boolean)
    .map(word => word.charAt(0).toUpperCase() + word.slice(1).toLowerCase())
    .join(' ')
}

export function getAvatarColor(email: string): { bg: string; text: string } {
  if (!email) {
    return {
      bg: 'var(--md-sys-color-primary-container)',
      text: 'var(--md-sys-color-on-primary-container)',
    }
  }

  // Pre-selected M3 tonal color pairs (bg, text) adapted for active light/dark scheme (contrast >= 7:1)
  const darkPalettes = [
    { bg: 'oklch(0.33 0.11 245)', text: 'oklch(0.92 0.06 245)' }, // Blue
    { bg: 'oklch(0.33 0.11 160)', text: 'oklch(0.92 0.06 160)' }, // Mint / Green
    { bg: 'oklch(0.33 0.11 290)', text: 'oklch(0.92 0.06 290)' }, // Purple
    { bg: 'oklch(0.33 0.11 40)', text: 'oklch(0.92 0.06 40)' },   // Amber / Orange
    { bg: 'oklch(0.33 0.11 200)', text: 'oklch(0.92 0.06 200)' }, // Cyan
    { bg: 'oklch(0.33 0.11 340)', text: 'oklch(0.92 0.06 340)' }, // Rose
  ]
  const lightPalettes = [
    { bg: 'oklch(0.90 0.06 245)', text: 'oklch(0.24 0.09 245)' }, // Blue
    { bg: 'oklch(0.90 0.06 160)', text: 'oklch(0.24 0.09 160)' }, // Mint / Green
    { bg: 'oklch(0.90 0.06 290)', text: 'oklch(0.24 0.09 290)' }, // Purple
    { bg: 'oklch(0.90 0.06 40)', text: 'oklch(0.24 0.09 40)' },   // Amber / Orange
    { bg: 'oklch(0.90 0.06 200)', text: 'oklch(0.24 0.09 200)' }, // Cyan
    { bg: 'oklch(0.90 0.06 340)', text: 'oklch(0.24 0.09 340)' }, // Rose
  ]
  const palettes = resolvedIsDark.value ? darkPalettes : lightPalettes

  let hash = 0
  for (let i = 0; i < email.length; i++) {
    hash = (hash << 5) - hash + email.charCodeAt(i)
    hash |= 0
  }
  const index = Math.abs(hash) % palettes.length
  return palettes[index]
}

export function getCustomAvatar(email: string): string | null {
  void avatarUpdateCounter.value
  if (!email) return null
  try {
    return localStorage.getItem(`lumen_avatar_${email.toLowerCase()}`)
  } catch {
    return null
  }
}

export function saveCustomAvatar(email: string, dataUrl: string): boolean {
  if (!email) return false
  try {
    localStorage.setItem(`lumen_avatar_${email.toLowerCase()}`, dataUrl)
    avatarUpdateCounter.value++
    return true
  } catch {
    return false
  }
}

export function processImageFile(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onerror = () => reject(new Error('Failed to read file'))
    reader.onload = (e) => {
      const img = new Image()
      img.onerror = () => reject(new Error('Failed to parse image'))
      img.onload = () => {
        const size = 128
        const canvas = document.createElement('canvas')
        canvas.width = size
        canvas.height = size
        const ctx = canvas.getContext('2d')
        if (!ctx) {
          reject(new Error('Canvas context unavailable'))
          return
        }

        const minDim = Math.min(img.width, img.height)
        const sx = (img.width - minDim) / 2
        const sy = (img.height - minDim) / 2

        ctx.drawImage(img, sx, sy, minDim, minDim, 0, 0, size, size)
        resolve(canvas.toDataURL('image/jpeg', 0.85))
      }
      img.src = e.target?.result as string
    }
    reader.readAsDataURL(file)
  })
}
