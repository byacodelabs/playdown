// run: node --import ./tests/ts-resolve.mjs tests/chatmd.test.mjs
import assert from "node:assert/strict";
import { render } from "../src/lib/markdown/render.ts";

// The phone chat renders with the desktop renderer, so what a message may contain is
// whatever the desktop shows. These are the things the old phone parser could not do.
const h = (s) => render(s).html;

// Tables (the two from the chat that came out as plain text), with alignment.
const t = h("| Langkah | Status |\n|---|---|\n| Review kode | ✅ |\n| Test | 🔄 sedang jalan |");
assert.match(t, /<table\b/);
assert.equal((t.match(/<th\b/g) ?? []).length, 2);
assert.equal((t.match(/<td\b/g) ?? []).length, 4);
assert.match(h("| a | b |\n|:--:|--:|\n| 1 | 2 |"), /text-align:center/);
assert.match(h("| a | `x \\| y` |\n|---|---|\n| 1 | 2 |"), /<code\b/);

// Emphasis, strike-through, quotes, nested lists, task lists, rules.
assert.match(h("an *italic* and ~~gone~~ word"), /<em>italic<\/em>.*<s>gone<\/s>/);
assert.match(h("> quoted"), /<blockquote\b/);
assert.match(h("- a\n  - b\n- c"), /<li[^>]*>a\s*<ul\b/);
assert.match(h("- [x] done\n- [ ] todo"), /task-list-item/);
assert.match(h("one\n\n---\n\ntwo"), /<hr/);

// Links: a written link is an anchor; a bare file name is not turned into a link
// (the component unlinks `CLAUDE.md`-style names; raw html is off).
assert.match(h("[docs](https://x.io/d)"), /<a href="https:\/\/x.io\/d">docs<\/a>/);
assert.doesNotMatch(h("<script>alert(1)</script>"), /<script>/);

console.log("chatmd ok");
