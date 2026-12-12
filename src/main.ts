import './base.css'
import { element } from './model'
import { settings } from './settings'

const view = location.search === '?overlay' ? 'overlay' : 'settings'
document.documentElement.dataset.view = view
const root = element('#app')
if (view === 'settings') void settings(root)
