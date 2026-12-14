import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import './index.css'
import GlassApp from './glass/GlassApp.tsx'

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <GlassApp />
  </StrictMode>,
)
