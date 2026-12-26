<!--
@component
The Diagnostics page under Settings: the synthetic editor, terminal, and chart
panels. It is imported only when the operator opens Diagnostics, so Home and
Settings never load these panels or their modules. Each panel lazy-loads its
own surface when opened.
-->
<script lang="ts">
  import ChartFeasibilityPanel from "../charts/ChartFeasibilityPanel.svelte";
  import EditorFeasibilityPanel from "../editor/EditorFeasibilityPanel.svelte";
  import TerminalFeasibilityPanel from "../terminal/TerminalFeasibilityPanel.svelte";
</script>

<h2 id="diagnostics-title" class="h5">Diagnostics</h2>
<p>Synthetic tools for package checks. They load only while this page is open.</p>
<EditorFeasibilityPanel />
<TerminalFeasibilityPanel />
<ChartFeasibilityPanel />
