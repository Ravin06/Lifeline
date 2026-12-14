# Lifeline UI

The app window's interface: React + Tailwind 4, Apple-style controls on smoked glass, with charts from
[Bklit UI](https://bklit.com). `pnpm build` bundles everything into one file,
`dist/index.html`, which Lifeline compiles into its `.exe` and shows in a WebView2 window.

```bash
pnpm install
pnpm dev     # opens with demo data (no Lifeline needed)
pnpm build   # then build Lifeline itself from the repo root
```

The demo data accepts `?mood=offline`, `?mood=reviving`, `?tab=activity` and `?tab=settings`.

`src/glass/` holds the screens and their building blocks (`kit.tsx`, `glass.css`).
`src/lib/bridge.ts` defines the state Lifeline sends and the commands the UI sends back.
