<!--
@component
The status bar along the bottom edge of the window: a row of labelled context
items and an optional trailing note.

It states context in text only and is not a live region, so a view that
announces a change keeps doing so once. A secondary value too long for its
slot is truncated and remains available as the item's tooltip; a primary value
keeps its width, and the trailing note is hidden below the desktop width.
-->
<script lang="ts" module>
  /** One labelled piece of context shown in the status bar. */
  export interface StatusBarItem {
    /** Short name of the context; unique within the bar. */
    readonly label: string;
    /** Current value in words; never secret material. */
    readonly value: string;
    /** Primary identity keeps its full width; other items shrink and truncate first. */
    readonly primary?: boolean;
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
  class="flex items-center gap-4 border-t border-surface-200-800 bg-surface-100-900 px-3 py-1 text-sm"
>
  <dl class="flex min-w-0 flex-1 items-center gap-5">
    {#each items as item (item.label)}
      <div class={["flex gap-1", item.primary ? "shrink-0" : "min-w-0"]}>
        <dt class="shrink-0 text-surface-700-300">{item.label}:</dt>
        <dd class={item.primary ? "whitespace-nowrap" : "truncate"} title={item.value}>
          {item.value}
        </dd>
      </div>
    {/each}
  </dl>
  {#if note !== undefined}
    <p class="hidden shrink-0 text-surface-700-300 lg:block">{note}</p>
  {/if}
</footer>
