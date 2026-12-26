/**
 * Types `.svelte` imports for Oxlint's type-aware program, which cannot run the
 * Svelte content mapper. `svelte-check` resolves the real component instead, so
 * it remains the authority on component props.
 */
declare module "*.svelte" {
  import type { Component } from "svelte";

  const component: Component;
  export default component;
}
