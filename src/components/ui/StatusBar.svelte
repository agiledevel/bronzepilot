<!--
@component
The status bar along the bottom edge of the window: a row of labelled context
items and an optional trailing note.

It states context in text only and is not a live region, so a view that
announces a change keeps doing so once. Context items wrap to fit the window,
and long values wrap within their slot. When a value has a detail, both share a
line and the value gives up space first. The trailing note uses wide windows.
-->
<script lang="ts" module>
  /** One labelled piece of context shown in the status bar. */
  export interface StatusBarItem {
    /** Short name of the context; unique within the bar. */
    readonly label: string;
    /** Current value in words; never secret material. */
    readonly value: string;
    /** Detail to keep visible alongside a long value, such as the applied namespace. */
    readonly detail?: string | undefined;
  }
</script>

<script lang="ts">
  interface Props {
    /** Accessible name of the status bar landmark. */
    label: string;
    /** Context items in display order. */
    items: readonly StatusBarItem[];
    /** Trailing note that does not change with context, such as the build stage. */
    note?: string | undefined;
  }

  let { label, items, note }: Props = $props();
</script>

<footer
  aria-label={label}
  class="flex shrink-0 items-center gap-4 border-t border-surface-200-800 bg-surface-100-900 px-3 py-1 text-xs leading-5"
>
  <dl class="flex min-w-0 flex-1 flex-wrap items-baseline gap-x-4">
    {#each items as item (item.label)}
      <div class="flex max-w-full min-w-0 items-baseline gap-1">
        <dt class="shrink-0 text-surface-700-300">{item.label}:</dt>
        {#if item.detail === undefined}
          <dd class="min-w-0 wrap-anywhere" title={item.value}>{item.value}</dd>
        {:else}
          <dd class="flex min-w-0 items-baseline gap-1" title={`${item.value} · ${item.detail}`}>
            <span class="min-w-0 truncate">{item.value}</span>
            <span class="max-w-[85%] shrink-0 truncate">{` · ${item.detail}`}</span>
          </dd>
        {/if}
      </div>
    {/each}
  </dl>
  {#if note !== undefined}
    <p class="hidden shrink-0 text-surface-700-300 xl:block">{note}</p>
  {/if}
</footer>
