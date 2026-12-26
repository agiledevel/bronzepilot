<!--
@component
The Settings view: saved credentials first, then a subordinate Diagnostics page
that hosts the synthetic editor, terminal, and chart panels. Those panels mount
only while Diagnostics is open, so Home and Settings load none of them. Leaving
Diagnostics returns focus to its entry button.
-->
<script lang="ts">
  import { tick, type Component, type ComponentProps } from "svelte";
  import CredentialsPanel from "./CredentialsPanel.svelte";

  interface Props {
    /** Shell state that owns the credential actions and storage mode. */
    shell: ComponentProps<typeof CredentialsPanel>["shell"];
  }

  let { shell }: Props = $props();

  let diagnostics = $state(false);
  let diagnosticsEntry = $state<HTMLButtonElement | undefined>(undefined);
  // Loaded on first open so the diagnostic modules stay out of Home and Settings.
  let diagnosticsPage = $state<Component | null>(null);
  const Page = $derived(diagnostics ? diagnosticsPage : null);

  /** Loads the Diagnostics page and shows it. */
  async function openDiagnostics(): Promise<void> {
    diagnosticsPage = (await import("./DiagnosticsPage.svelte")).default;
    diagnostics = true;
  }

  /** Hides Diagnostics and returns keyboard focus to the control that opened it. */
  async function closeDiagnostics(): Promise<void> {
    diagnostics = false;
    await tick();
    diagnosticsEntry?.focus();
  }
</script>

{#if Page !== null}
  <section class="grid max-w-4xl gap-4" aria-labelledby="diagnostics-title">
    <div>
      <button
        type="button"
        class="btn preset-outlined-surface-500"
        onclick={() => void closeDiagnostics()}
      >
        Back to settings
      </button>
    </div>
    <Page />
  </section>
{:else}
  <CredentialsPanel {shell} />
  <div>
    <button
      type="button"
      class="btn preset-outlined-surface-500"
      bind:this={diagnosticsEntry}
      onclick={() => void openDiagnostics()}
    >
      Diagnostics
    </button>
  </div>
{/if}
