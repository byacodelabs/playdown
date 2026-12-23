<script lang="ts">
  import type { FileNode } from "../types";
  import { groups } from "../stores/groups.svelte";
  import { ui } from "../stores/ui.svelte";
  import { nodeMenuItems, openInBrowser, parentDir, selectionMenuItems, topLevel } from "../fileActions";
  import { IS_MAC } from "../stores/keymap.svelte";
  import { iconFor } from "../fileIcons";
  import { isHtml } from "../fileKind";
  import { isRemote } from "../tauri/fs";
  import { draggable } from "../actions/dnd";
  import { drag } from "../stores/drag.svelte";
  import Self from "./FileTree.svelte";

  let { nodes, depth }: { nodes: FileNode[]; depth: number } = $props();

  let expanded = $state<Record<string, boolean>>({});

  function toggle(path: string) {
    expanded[path] = !expanded[path];
  }

  // Asked to show a path (explorerReveal.ts): open the folders on the way to it. Folders
  // opened here mount their own tree, which does the same for the next level.
  $effect(() => {
    const t = ui.revealTarget;
    if (!t) return;
    for (const n of nodes) {
      if (!n.is_dir) continue;
      const base = n.path.replace(/[/\\]+$/, "");
      if (t === n.path || t.startsWith(base + "/") || t.startsWith(base + "\\")) expanded[n.path] = true;
    }
  });

  function onContext(e: MouseEvent, node: FileNode) {
    e.preventDefault();
    e.stopPropagation();
    // Right-click inside a multi-selection acts on all of it.
    if (ui.multi.length > 1 && ui.multi.includes(node.path)) {
      ui.showMenu(e.clientX, e.clientY, selectionMenuItems(topLevel(ui.multi)));
      return;
    }
    ui.select(node.path, node.is_dir);
    ui.showMenu(e.clientX, e.clientY, nodeMenuItems(node));
  }

  /** ⌘-click (Ctrl-click off macOS, where Ctrl-click is the context menu)
   *  and Shift-click pick rows instead of opening them. Returns true when
   *  the click was such a pick. */
  function pick(e: MouseEvent, node: FileNode): boolean {
    const row = e.currentTarget as HTMLElement;
    if (IS_MAC ? e.metaKey : e.ctrlKey) {
      ui.toggleSelect(node.path, node.is_dir);
      row.focus();
      return true;
    }
    if (e.shiftKey && ui.selectedPath) {
      // Tree order is the on-screen order of the visible rows.
      const rows = [...(row.closest(".tree") ?? document).querySelectorAll<HTMLElement>(".row[data-path]")];
      const paths = rows.map((r) => r.dataset.path!);
      const a = paths.indexOf(ui.selectedPath);
      const b = paths.indexOf(node.path);
      if (a >= 0 && b >= 0) {
        ui.selectRange(paths.slice(Math.min(a, b), Math.max(a, b) + 1));
        row.focus();
        return true;
      }
    }
    return false;
  }

  /** Dragging a row that is part of a multi-selection drags all of it. */
  function dragData(node: FileNode) {
    if (ui.multi.length > 1 && ui.multi.includes(node.path)) {
      const paths = topLevel(ui.multi);
      return { kind: "node" as const, path: node.path, paths, label: `${paths.length} items` };
    }
    return { kind: "node" as const, path: node.path, label: node.name };
  }

</script>

{#snippet ficon(name: string, isDir: boolean)}
  <svg class="fticon" viewBox="0 0 24 24" width="16" height="16">{@html iconFor(name, isDir)}</svg>
{/snippet}

<ul class="filetree" class:nested={depth > 0}>
  {#each nodes as node (node.path)}
    <li>
      {#if node.is_dir}
        <button
          class="row dir"
          class:selected={ui.isSelected(node.path)}
          class:drop-target={drag.dropPath === node.path}
          data-path={node.path}
          use:draggable={() => dragData(node)}
          onclick={(e) => {
            if (pick(e, node)) return;
            ui.select(node.path, true);
            (e.currentTarget as HTMLElement).focus();
            toggle(node.path);
          }}
          oncontextmenu={(e) => onContext(e, node)}
        >
          <span class="caret" class:open={expanded[node.path]}>
            <svg width="10" height="10" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
              <path d="m5.5 3.5 5 4.5-5 4.5" />
            </svg>
          </span>
          {@render ficon(node.name, true)}
          <span class="label">{node.name}</span>
        </button>
        {#if expanded[node.path] && node.children}
          <Self nodes={node.children} depth={depth + 1} />
        {/if}
      {:else}
        <button
          class="row file"
          class:active={groups.activeTab?.path === node.path}
          class:selected={ui.isSelected(node.path)}
          class:drop-into={drag.dropPath !== null && drag.dropPath === parentDir(node.path)}
          data-path={node.path}
          use:draggable={() => dragData(node)}
          onclick={(e) => {
            if (pick(e, node)) return;
            ui.select(node.path, false);
            (e.currentTarget as HTMLElement).focus();
            groups
              .openFile(node.path, node.name)
              .catch((err) => ui.flash(`Couldn't open ${node.name}: ${err}`));
          }}
          ondblclick={() => isHtml(node.path) && !isRemote(node.path) && openInBrowser(node.path)}
          oncontextmenu={(e) => onContext(e, node)}
        >
          <span class="caret-spacer"></span>
          {@render ficon(node.name, false)}
          <span class="label">{node.name}</span>
        </button>
      {/if}
    </li>
  {/each}
</ul>
