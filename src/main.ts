import './base.css'
import { element } from './model'
import { settings } from './settings'
import { overlay } from './overlay'

const drawing = location.search === '?overlay'
document.documentElement.dataset.view = drawing ? 'overlay' : 'settings'
const root = element('#app')
void (drawing ? overlay(root) : settings(root))
