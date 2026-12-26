<!--
@component
Lists bounded Pod summaries through the Rust-owned Kubernetes session.

The shell owns the credential session and the Svelte Query cache owns server
projections. The three fields are a draft owned by the shell state: they reach
the backend only when submitted, from Enter in any field or List Pods, and
Escape restores them from the last applied query. The applied context and
namespace are the only identity shown for the list, the live watch and its
errors; the shell title names them. The Pod table is the only scrolling region,
and its header stays visible while rows scroll.
-->
<script lang="ts">
  import type { CreateQueryResult } from "@tanstack/svelte-query";
  import { tick } from "svelte";
  import SelectField from "../../components/ui/SelectField.svelte";
  import StatusMessage from "../../components/ui/StatusMessage.svelte";
  import type { KubernetesPodListDto } from "../../lib/ipc/generated/KubernetesPodListDto";
  import type { KubernetesWorkloadsState } from "../../lib/state/kubernetesWorkloads.svelte";

  interface Props {
    /** Kubernetes context state owned by the application shell. */
    workloads: KubernetesWorkloadsState;
    /** Applied snapshot observed by the shell across navigation. */
    query: CreateQueryResult<KubernetesPodListDto>;
  }

  let { workloads, query }: Props = $props();
  let loadContextsButton: HTMLButtonElement | undefined = $state();
  let openSessionButton: HTMLButtonElement | undefined = $state();

  const credentials = $derived(
    workloads.credentials.map((credential) => ({
      value: credential.credential_handle,
      label: `${credential.context_label} (${credential.storage_mode.replaceAll("_", " ")})`,
    })),
  );
  const listErrorMessage = $derived(query.isError ? workloads.podListError(query.error) : null);
  const canStopWatch = $derived(
    workloads.watchStatus === "connecting" || workloads.watchStatus === "live",
  );
  const canReconnectWatch = $derived(
    workloads.watchStatus === "stale" || workloads.watchStatus === "failed",
  );
  const watchActionText = $derived(
    canStopWatch
      ? "Stop live watch"
      : canReconnectWatch
        ? "Reconnect live watch"
        : "Start live watch",
  );
  const displayedPods = $derived(workloads.watchPods);
  const readinessLabel = (readiness: string): string => readiness.replaceAll("_", " ");

  /** Returns focus to the session controls after the focused Close button is removed. */
  async function closeSession(button: HTMLButtonElement): Promise<void> {
    const hadFocus = button === document.activeElement;
    await workloads.closeSession();
    await tick();
    if (
      hadFocus &&
      (document.activeElement === document.body || document.activeElement === button)
    ) {
      const next =
        workloads.session === null && openSessionButton?.disabled === false
          ? openSessionButton
          : (loadContextsButton ?? button);
      next.focus();
    }
  }

  /** Adds a keyboard stop while the table has content outside its scroll area. */
  function makeTableScrollable(region: HTMLDivElement): () => void {
    if (typeof ResizeObserver === "undefined") {
      region.tabIndex = 0;
      return () => undefined;
    }
    function updateTabStop(): void {
      const scrolls =
        region.scrollHeight > region.clientHeight || region.scrollWidth > region.clientWidth;
      region.tabIndex = scrolls ? 0 : -1;
    }

    const observer = new ResizeObserver(updateTabStop);
    observer.observe(region);
    const table = region.querySelector("table");
    if (table !== null) observer.observe(table);
    updateTabStop();
    return () => observer.disconnect();
  }

  /** Escape abandons unsubmitted edits and restores the applied fields without listing. */
  function restoreOnEscape(event: KeyboardEvent): void {
    if (event.key === "Escape") {
      event.preventDefault();
      workloads.restoreDraft();
    }
  }
</script>

<section class="flex min-h-0 min-w-0 flex-1 flex-col gap-2">
  <section class="grid shrink-0 gap-2" aria-labelledby="context-title">
    <h2 id="context-title" class="sr-only">Kubernetes context</h2>
    {#if workloads.session === null}
      <p>No Kubernetes session is open.</p>
      <div class="flex flex-wrap items-end gap-2">
        <button
          bind:this={loadContextsButton}
          type="button"
          class="btn preset-outlined-surface-500"
          disabled={!workloads.native || workloads.busy}
          aria-busy={workloads.busy}
          onclick={() => void workloads.loadCredentials()}
        >
          Load saved contexts
        </button>
        {#if workloads.credentials.length > 0}
          <div class="min-w-56 flex-1">
            <SelectField
              label="Saved Kubernetes context"
              options={credentials.map((credential) => ({
                value: credential.value,
                label: credential.label,
              }))}
              value={workloads.selectedHandle}
              disabled={workloads.busy}
              onChange={(handle) => workloads.selectCredential(handle)}
            />
          </div>
          <button
            bind:this={openSessionButton}
            type="button"
            class="btn preset-primary-action"
            disabled={!workloads.native || workloads.busy || workloads.selectedHandle === ""}
            aria-busy={workloads.busy}
            onclick={() => void workloads.openSession()}
          >
            Open Kubernetes session
          </button>
        {/if}
      </div>
      {#if workloads.credentials.length === 0 && !workloads.busy && workloads.native}
        <p role="status">Load saved contexts to choose an imported kubeconfig.</p>
      {:else if !workloads.native}
        <p>
          Import a kubeconfig in Settings, then open this view in the native desktop application.
        </p>
      {/if}
    {:else}
      <form
        class="grid gap-2"
        onsubmit={(event) => {
          event.preventDefault();
          workloads.listPods();
        }}
      >
        <div class="flex flex-wrap gap-2">
          <label class="grid min-w-40 flex-1 gap-1">
            <span class="text-sm font-medium">Namespace</span>
            <input
              class="input w-full"
              bind:value={workloads.namespace}
              autocomplete="off"
              onkeydown={restoreOnEscape}
            />
          </label>
          <label class="grid min-w-40 flex-1 gap-1">
            <span class="text-sm font-medium">Label selector (optional)</span>
            <input
              class="input w-full"
              bind:value={workloads.labelSelector}
              autocomplete="off"
              placeholder="app=web"
              onkeydown={restoreOnEscape}
            />
          </label>
          <label class="grid min-w-40 flex-1 gap-1">
            <span class="text-sm font-medium">Field selector (optional)</span>
            <input
              class="input w-full"
              bind:value={workloads.fieldSelector}
              autocomplete="off"
              placeholder="status.phase=Running"
              onkeydown={restoreOnEscape}
            />
          </label>
        </div>
        <div class="flex flex-wrap items-center gap-2">
          <button
            type="submit"
            class="btn preset-primary-action"
            disabled={!workloads.native || workloads.busy}
            aria-busy={query.isFetching}
          >
            List Pods
          </button>
          <button
            type="button"
            class="btn preset-outlined-surface-500"
            disabled={workloads.busy}
            onclick={(event) => void closeSession(event.currentTarget)}
          >
            Close Kubernetes session
          </button>
          {#if query.data !== undefined}
            <button
              type="button"
              class={[
                "btn",
                canReconnectWatch ? "preset-primary-action" : "preset-outlined-surface-500",
              ]}
              disabled={
                !canStopWatch && (!workloads.native || !query.data.complete || query.isFetching)
              }
              onclick={() => void (canStopWatch ? workloads.stopWatch() : workloads.startWatch())}
            >
              {watchActionText}
            </button>
          {/if}
        </div>
      </form>
    {/if}
    {#if workloads.actionError !== null}
      <StatusMessage role="alert" tone="error" message={workloads.actionError} />
    {/if}
  </section>

  {#if workloads.session !== null}
    <section class="flex min-h-0 min-w-0 flex-1 flex-col gap-2" aria-labelledby="pod-list-title">
      <h2 id="pod-list-title" class="sr-only">Pods</h2>
      {#if workloads.hasRequestedPods && query.isFetching}
        <p role="status" aria-live="polite">Loading Pod summaries…</p>
      {/if}
      {#if listErrorMessage !== null}
        <StatusMessage role="alert" tone="error" message={listErrorMessage} />
      {/if}
      {#if query.data !== undefined}
        {#if workloads.watchStatus === "connecting"}
          <p role="status" aria-live="polite">Connecting the live Pod watch…</p>
        {:else if workloads.watchStatus === "live"}
          <p role="status" aria-live="polite">Live Pod updates are current.</p>
        {/if}
        {#if workloads.watchStatus === "stale"}
          <StatusMessage
            role="status"
            tone="warning"
            message={
              workloads.watchError ?? "Pod data is stale until a complete watch snapshot arrives."
            }
          />
        {:else if workloads.watchStatus === "failed"}
          <StatusMessage
            role="alert"
            tone="error"
            message={workloads.watchError ?? "The live Pod watch failed."}
          />
        {/if}
        {#if query.data.complete}
          <p role="status" class="shrink-0">
            {displayedPods.length === 0
              ? "No Pods were found in this namespace."
              : `${displayedPods.length} Pod summaries${workloads.watchStatus === "live" ? " · live" : ""}`}
          </p>
        {:else}
          <StatusMessage
            role="status"
            tone="warning"
            message={`Partial Pod list: ${query.data.items.length} summaries reached the backend collection limit.`}
          />
        {/if}
        {#if displayedPods.length > 0}
          <div
            class="min-h-0 min-w-0 flex-1 overflow-auto rounded-base border border-surface-200-800"
            role="region"
            aria-label="Pod table scroll area"
            {@attach makeTableScrollable}
          >
            <table class="w-full min-w-[36rem] text-left text-base">
              <caption class="sr-only">
                Pod summaries for namespace
                {query.data.namespace}
              </caption>
              <thead class="sticky top-0 z-10 bg-surface-100-900 text-surface-700-300">
                <tr>
                  <th scope="col" class="px-2 py-1">Name</th>
                  <th scope="col" class="px-2 py-1">Phase</th>
                  <th scope="col" class="px-2 py-1">Readiness</th>
                </tr>
              </thead>
              <tbody>
                {#each displayedPods as pod (`${pod.namespace}/${pod.name}/${pod.uid}`)}
                  <tr class="border-t border-surface-200-800" data-pod-uid={pod.uid}>
                    <th
                      scope="row"
                      class="max-w-64 truncate px-2 py-1 font-medium"
                      title={pod.name}
                    >
                      {pod.name}
                    </th>
                    <td class="px-2 py-1">{pod.phase}</td>
                    <td class="px-2 py-1">{readinessLabel(pod.readiness)}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          </div>
        {/if}
      {/if}
    </section>
  {/if}
</section>
