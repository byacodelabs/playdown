import assert from "node:assert/strict";
import { inline, pathOf, absPath } from "../src/tablet/phone/chat/lib.ts";

// Paths in code spans (same rule as the desktop chat).
assert.deepEqual(pathOf("src/a.ts:12:3"), { raw: "src/a.ts", line: 12 });
assert.deepEqual(pathOf("README.md#L5"), { raw: "README.md", line: 5 });
assert.deepEqual(pathOf("/etc/hosts"), { raw: "/etc/hosts", line: undefined });
assert.deepEqual(pathOf("./x/y.rs"), { raw: "./x/y.rs", line: undefined });
assert.equal(pathOf("and/or word"), null, "prose with a space is not a path");
assert.equal(pathOf("npm install"), null);
assert.equal(pathOf("foo"), null, "a bare word has no extension");
assert.equal(pathOf("https://example.com/a.html"), null, "a web link is not a path");
assert.equal(pathOf("a*b.txt"), null);

// Made absolute against the session's folder.
assert.equal(absPath("src/a.ts", "/tmp/proj"), "/tmp/proj/src/a.ts");
assert.equal(absPath("./a.ts", "/tmp/proj"), "/tmp/proj/a.ts");
assert.equal(absPath("../b/c.ts", "/tmp/proj/x"), "/tmp/proj/b/c.ts");
assert.equal(absPath("/etc/hosts", "/tmp/proj"), "/etc/hosts");
assert.equal(absPath("~/notes.md", "/tmp/proj"), null, "home cannot be told from a device");
assert.equal(absPath("a.ts", ""), null, "no folder to resolve against");
assert.equal(absPath("src\\a.ts", "C:\\work\\p"), "C:\\work\\p\\src\\a.ts");

// Inline: links, trailing punctuation, markdown links, code, bold.
const k = (s) => inline(s).map((x) => x.k + ":" + x.s).join("|");
assert.equal(k("see https://example.com/a?b=1."), "t:see |url:https://example.com/a?b=1|t:.");
assert.equal(k("(https://x.io/y)"), "t:(|url:https://x.io/y|t:)");
assert.deepEqual(inline("[docs](https://x.io/d)"), [{ k: "url", s: "docs", url: "https://x.io/d" }]);
assert.deepEqual(inline("`src/a.ts:3`"), [{ k: "code", s: "src/a.ts:3", path: { raw: "src/a.ts", line: 3 } }]);
assert.deepEqual(inline("`npm i`"), [{ k: "code", s: "npm i" }]);
assert.equal(k("a **b** c"), "t:a |b:b|t: c");
assert.equal(k("a lone ` tick"), "t:a lone ` tick");
console.log("chatlinks ok");
