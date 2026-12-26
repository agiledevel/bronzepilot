/**
 * Types `.svelte` imports for Oxlint's type-aware program, which cannot run the
 * Svelte content mapper. `svelte-check` resolves the real component instead, so
 * it remains the authority on component props. Svelte's own declaration is removed
 * by `patches/`, because `svelte-check` would otherwise delete it on its first run.
 */
declare module "*.svelte" {
  import type { Component } from "svelte";

  const component: Component;
  export default component;
}
