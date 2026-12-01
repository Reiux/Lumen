import { createApp } from 'vue'
import '@materialwebunofficial/md3e-web'
import 'vue-sonner/style.css'
import App from './App.vue'
import { initInputModality } from './utils/modality'
import { initTheme } from './utils/theme'

if (typeof document !== 'undefined') {
  document.documentElement.setAttribute('data-motion-scheme', 'expressive')
}

initInputModality()

// Apply Material 3 Expressive dynamic theme from user choice or default seed
initTheme()

if (import.meta.env.DEV) {
  import('./utils/flickerDebug').then(({ initFlickerDebug }) => {
    initFlickerDebug()
  })
}

import { i18n } from './i18n'

const app = createApp(App)
app.use(i18n)
app.mount('#app')

