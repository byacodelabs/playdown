<script lang="ts">
  import type { Json, PermissionRequest } from "./protocol";
  import type { ClaudeUiSession } from "./session.svelte";
  import { toolTitle, toolDiff, relPath } from "./tools";
  import Markdown from "./Markdown.svelte";
  import { onMount } from "svelte";

  // A request from Claude waiting for the user: a tool permission, a question
  // (AskUserQuestion) or a plan to approve (ExitPlanMode).
  let { session, req, active }: { session: ClaudeUiSession; req: PermissionRequest; active: boolean } = $props();

  let root: HTMLDivElement;
  // Digits answer only while focus is inside this card. Take the keyboard from
  // the composer when the request arrives, but only if the user was already in
  // this chat: never pull focus out of an editor or another pane. Digits typed
  // in the first moment still belong to what the user was typing.
  const armedAt = Date.now() + 500;
  onMount(() => {
    if (active && root?.closest(".cu-view")?.contains(document.activeElement)) root.focus();
  });

  let feedback = $state("");
  let denying = $state(false);
  const i = $derived(req.input ?? {});
  const title = $derived(toolTitle({ name: req.toolName, input: i }, session.cwd));
  const diff = $derived(
    toolDiff({ kind: "tool", key: "", id: "", name: req.toolName, input: i, partial: "", done: false, startedAt: 0, children: [] }),
  );

  /** "don't ask again" label from the CLI's suggestion. */
  function alwaysLabel(s: Json[] | undefined): string | null {
    if (!s?.length) return null;
    const mode = s.find((x) => x.type === "setMode");
    if (mode?.mode === "acceptEdits") return "Yes, allow all edits this session";
    const rules = s.flatMap((x) => (Array.isArray(x.rules) ? x.rules : []));
    const dirs = s.flatMap((x) => (Array.isArray(x.directories) ? x.directories : []));
    if (rules.length) {
      const r = rules.map((r: Json) => (r.ruleContent ? `${r.toolName}(${r.ruleContent})` : r.toolName)).join(", ");
      return `Yes, and don't ask again for ${r}`;
    }
    if (dirs.length) return `Yes, and allow access to ${dirs.map((d: string) => relPath(d, session.cwd) || d).join(", ")}`;
    return "Yes, and don't ask again";
  }
  const always = $derived(alwaysLabel(req.suggestions));

  // ---- AskUserQuestion -----------------------------------------------------
  const questions = $derived<Json[]>(req.toolName === "AskUserQuestion" && Array.isArray(i.questions) ? i.questions : []);
  let picks = $state<Record<string, string[]>>({});
  let other = $state<Record<string, string>>({});

  function pick(q: Json, label: string) {
    const cur = picks[q.question] ?? [];
    picks[q.question] = q.multiSelect ? (cur.includes(label) ? cur.filter((x) => x !== label) : [...cur, label]) : [label];
  }
  const answers = $derived.by(() => {
    const out: Record<string, string> = {};
    for (const q of questions) {
      const chosen = [...(picks[q.question] ?? [])];
      const o = other[q.question]?.trim();
      if (o) chosen.push(o);
      if (chosen.length) out[q.question] = chosen.join(", ");
    }
    return out;
  });
  const allAnswered = $derived(questions.every((q) => answers[q.question]));

  function submitAnswers() {
    if (!allAnswered) return;
    void session.allow(req, { updatedInput: { ...i, answers } });
  }

  // ---- actions -------------------------------------------------------------
  function yes() {
    void session.allow(req);
  }
  function yesAlways() {
    void session.allow(req, { always: true });
  }
  function no() {
    if (!denying) {
      denying = true;
      return;
    }
    void session.deny(req, feedback.trim() ? `The user said: ${feedback.trim()}` : "The user declined this action.");
  }

  function onKey(e: KeyboardEvent) {
    // The card may already be gone (a key that answered it bubbles up here).
    if (!req || e.defaultPrevented || e.repeat) return;
    // ⌘/Ctrl/Alt + digit belongs to the app (switch tab), not to this card.
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    if (Date.now() < armedAt) return;
    const t = e.target as HTMLElement;
    if (t.closest("textarea, input, [contenteditable]")) return;
    if (questions.length) return;
    if (req.toolName === "ExitPlanMode") {
      if (e.key === "1") void session.allow(req, { setMode: "acceptEdits" });
      else if (e.key === "2") void session.allow(req, { setMode: "default" });
      else if (e.key === "3") denying = true;
      else return;
    } else {
      // "Always" saves a permanent rule: click only, never a stray key.
      if (e.key === "1") yes();
      else if (e.key === "3" || (e.key === "2" && !always)) denying = true;
      else return;
    }
    e.preventDefault();
  }
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div class="cu-perm" bind:this={root} tabindex="-1" onkeydown={onKey}>
  {#if questions.length}
    <div class="cu-perm-title">Claude has {questions.length === 1 ? "a question" : `${questions.length} questions`}</div>
    {#each questions as q (q.question)}
      <div class="cu-askq">
        {#if q.header}<span class="cu-chip">{q.header}</span>{/if}
        <div class="cu-askq-text">{q.question}</div>
        <div class="cu-opts">
          {#each q.options ?? [] as o, n (n)}
            <button class="cu-opt" class:on={(picks[q.question] ?? []).includes(o.label)} onclick={() => pick(q, o.label)}>
              <span class="cu-opt-label">{o.label}</span>
              {#if o.description}<span class="cu-opt-desc">{o.description}</span>{/if}
            </button>
          {/each}
          <input class="cu-other" placeholder="Other…" bind:value={other[q.question]} />
        </div>
      </div>
    {/each}
    <div class="cu-perm-actions">
      <button class="btn-primary" disabled={!allAnswered} onclick={submitAnswers}>Submit answers</button>
      <button class="btn-secondary" onclick={() => session.deny(req, "The user dismissed the question.")}>Dismiss</button>
    </div>
  {:else if req.toolName === "ExitPlanMode"}
    <div class="cu-perm-title">Ready to code? Here is Claude's plan:</div>
    <div class="cu-plan"><Markdown text={String(i.plan ?? "")} /></div>
    <div class="cu-perm-actions col">
      <button class="cu-choice" onclick={() => session.allow(req, { setMode: "acceptEdits" })}><kbd>1</kbd> Yes, and auto-accept edits</button>
      <button class="cu-choice" onclick={() => session.allow(req, { setMode: "default" })}><kbd>2</kbd> Yes, and ask before each edit</button>
      <button class="cu-choice" onclick={no}><kbd>3</kbd> No, keep planning</button>
    </div>
  {:else}
    <div class="cu-perm-title">Allow <b>{title.verb}</b>{title.detail && req.toolName !== "Bash" ? ` ${title.detail}` : ""}?</div>
    {#if req.toolName === "Bash"}
      <pre class="cu-cmd"><span class="cu-prompt">$</span> {i.command ?? ""}</pre>
      {#if i.description}<div class="cu-faint cu-pad">{i.description}</div>{/if}
    {:else if diff}
      <div class="cu-diff cu-perm-diff">
        {#each diff.slice(0, 40) as l, n (n)}
          <div class="cu-dl {l.kind}"><span class="cu-dg">{l.kind === "add" ? "+" : l.kind === "del" ? "-" : " "}</span>{l.text}</div>
        {/each}
        {#if diff.length > 40}<div class="cu-dl hunk">… {diff.length - 40} more lines</div>{/if}
      </div>
    {:else if req.toolName.startsWith("mcp__") || !title.detail}
      <pre class="cu-out cu-faint">{JSON.stringify(i, null, 2)}</pre>
    {/if}
    {#if req.description && req.toolName !== "Bash" && !diff}<div class="cu-faint cu-pad">{req.description}</div>{/if}
    <div class="cu-perm-actions col">
      <button class="cu-choice" onclick={yes}><kbd>1</kbd> Yes</button>
      {#if always}<button class="cu-choice" onclick={yesAlways}><kbd title="Click only: this saves a permanent rule">click</kbd> {always}</button>{/if}
      <button class="cu-choice" onclick={no}><kbd>{always ? 3 : 2}</kbd> No, tell Claude what to do instead</button>
    </div>
  {/if}
  {#if denying}
    <div class="cu-deny">
      <!-- svelte-ignore a11y_autofocus -->
      <textarea
        autofocus
        rows="2"
        placeholder="What should Claude do instead? (optional)"
        bind:value={feedback}
        onkeydown={(e) => {
          if (e.key === "Enter" && !e.shiftKey && !e.isComposing) {
            e.preventDefault();
            void session.deny(req, feedback.trim() ? `The user said: ${feedback.trim()}` : "The user declined this action.");
          } else if (e.key === "Escape") denying = false;
        }}
      ></textarea>
      <div class="cu-faint">Enter to send · Esc to go back</div>
    </div>
  {/if}
</div>
