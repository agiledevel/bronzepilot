# Bronzepilot icon

[app-icon.svg](app-icon.svg) is the source of the icon: a bronze Greek helmet with pilot goggles on a navy tile. It was drawn as a vector for this project on 2026-12-26 and contains no third-party artwork, trademark or lettering.

[app-icon.png](app-icon.png) is that drawing at 1024 × 1024 pixels with a transparent background, rendered in Chromium. The desktop icons are generated from the PNG:

```sh
pnpm icons:generate
pnpm icons:check
```

To change the icon, edit the SVG, render it again to the PNG, and look at it at 16, 24 and 32 pixels on a light and a dark background before generating. Never edit the files under `src-tauri/icons/` by hand.

The pinned Tauri CLI writes the PNG, ICO and ICNS files. [scripts/icons.ts](../scripts/icons.ts) puts the ICNS chunks in a fixed order, because the CLI does not, and changes no image data.
