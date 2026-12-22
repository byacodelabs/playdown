//! Rules: the `##` sections of each agent's instruction file. A row is one
//! section title; a cell says whether that agent reads a file holding it.

use super::sections::{self, norm_body, norm_title};
use super::{
    bit, cell, clip, main_variant, read_text, renumber, show, Extra, Layout, Mask, Note, Place,
    Row, AGENTS, ANTIGRAVITY, CLAUDE, CODEX, COPILOT, OPENCODE,
};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

/// Larger files are shown as "not managed": nobody writes rules that long by
/// hand, and reading them on every scan is not worth it.
const MAX_FILE: u64 = 512 * 1024;
/// Codex stops adding instruction files at this total (its default for
/// `project_doc_max_bytes`).
const CODEX_LIMIT: u64 = 32 * 1024;
/// Antigravity's limit for one rule file.
const ANTIGRAVITY_LIMIT: u64 = 24_000;
const MAX_DESCRIPTION: usize = 160;

// Column positions, for notes and locks.
const CLAUDE_AT: usize = 0;
const CODEX_AT: usize = 1;
const OPENCODE_AT: usize = 2;
const COPILOT_AT: usize = 3;
const ANTIGRAVITY_AT: usize = 4;

pub(super) struct Rules {
    pub rows: Vec<Row>,
    /// Per agent: why its rules cannot be changed from here.
    pub locked: [Option<String>; 5],
}

/// The instruction files of one scope, and who reads each.
#[derive(Default)]
struct Files {
    list: Vec<(PathBuf, Mask)>,
    locked: [Option<String>; 5],
    /// OpenCode has no file of its own here and reads Claude Code's.
    opencode_via_claude: bool,
}

impl Files {
    fn add(&mut self, path: PathBuf, readers: Mask) {
        match self.list.iter_mut().find(|f| f.0 == path) {
            Some(f) => f.1 |= readers,
            None => self.list.push((path, readers)),
        }
    }

    fn read_by(&self, path: &Path, agent: Mask) -> bool {
        self.list.iter().any(|f| f.0 == path && f.1 & agent != 0)
    }
}

fn note(agent: usize, text: impl Into<String>) -> Note {
    Note {
        kind: "rules",
        agent: Some(AGENTS[agent].id),
        text: text.into(),
    }
}

fn has_text(path: &Path) -> bool {
    std::fs::read(path).is_ok_and(|b| b.iter().any(|c| !c.is_ascii_whitespace()))
}

fn size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

/// Codex reads `AGENTS.override.md` instead of `AGENTS.md` whenever the
/// override has text (learn.chatgpt.com/docs/agent-configuration/agents-md,
/// checked 2026-12-22). Returns the file it reads.
fn codex(dir: &Path, files: &mut Files, notes: &mut Vec<Note>) -> PathBuf {
    let over = dir.join("AGENTS.override.md");
    let read = if has_text(&over) {
        files.locked[CODEX_AT] = Some(
            "Codex reads AGENTS.override.md here and ignores AGENTS.md. Empty or remove the override to manage Codex rules."
                .to_string(),
        );
        notes.push(note(
            CODEX_AT,
            "Codex reads AGENTS.override.md here, not AGENTS.md.",
        ));
        over
    } else {
        dir.join("AGENTS.md")
    };
    files.add(read.clone(), CODEX);
    read
}

fn global(l: &Layout, files: &mut Files, notes: &mut Vec<Note>) {
    // Claude Code: code.claude.com/docs/en/memory (2026-12-22).
    let claude_md = l.claude.join("CLAUDE.md");
    files.add(claude_md.clone(), CLAUDE);

    let codex_md = codex(&l.codex, files, notes);
    if size(&codex_md) > CODEX_LIMIT {
        notes.push(note(
            CODEX_AT,
            "Codex's rule file is larger than its default limit of 32 KiB: the end may not be read.",
        ));
    }

    // OpenCode: its own file, and only when that file does not exist,
    // `~/.claude/CLAUDE.md` (opencode.ai/docs/rules, 2026-12-22).
    let own = l.opencode.join("AGENTS.md");
    let fallback = l.home.join(".claude/CLAUDE.md");
    if own.exists() {
        files.add(own, OPENCODE);
    } else if fallback.is_file() {
        files.opencode_via_claude = fallback == claude_md;
        notes.push(note(
            OPENCODE_AT,
            "OpenCode has no rule file of its own: it reads Claude Code's (~/.claude/CLAUDE.md).",
        ));
        files.add(fallback, OPENCODE);
    }

    // Copilot CLI: docs.github.com/en/copilot/how-tos/copilot-cli
    // /customize-copilot/add-custom-instructions (2026-12-22).
    files.add(l.copilot.join("copilot-instructions.md"), COPILOT);

    // Antigravity reads all four and joins them (antigravity.google/docs
    // /rules, 2026-12-22).
    for name in [
        "GEMINI.md",
        "AGENTS.md",
        "config/GEMINI.md",
        "config/AGENTS.md",
    ] {
        files.add(l.gemini.join(name), ANTIGRAVITY);
    }
}

fn project(l: &Layout, r: &Path, files: &mut Files, notes: &mut Vec<Note>) {
    // Claude Code: code.claude.com/docs/en/memory (2026-12-22). AGENTS.md is
    // read only when there is no CLAUDE.md here or above, when a CLAUDE.md
    // imports it, or when the user's settings ask for both.
    let own = [
        r.join("CLAUDE.md"),
        r.join(".claude/CLAUDE.md"),
        r.join("CLAUDE.local.md"),
    ];
    for f in &own {
        files.add(f.clone(), CLAUDE);
    }
    let agents_md = r.join("AGENTS.md");
    let has_claude_md =
        own.iter().any(|f| f.is_file()) || r.ancestors().skip(1).any(|a| claude_md_in(l, a));
    let both = reads_both_setting(&l.claude);
    for target in [agents_md.clone(), r.join(".claude/AGENTS.md")] {
        if !has_claude_md || both || own.iter().any(|f| imports(f, &target, &l.home)) {
            files.add(target, CLAUDE);
        }
    }
    if agents_md.is_file() && !files.read_by(&agents_md, CLAUDE) {
        notes.push(note(
            CLAUDE_AT,
            "Claude Code does not read AGENTS.md in this project: there is a CLAUDE.md and it has no @AGENTS.md line.",
        ));
    }

    // Codex joins the user's file and the project's, up to one size limit.
    let codex_md = codex(r, files, notes);
    let user_md = [
        l.codex.join("AGENTS.override.md"),
        l.codex.join("AGENTS.md"),
    ];
    let user_size = user_md.iter().find(|f| has_text(f)).map_or(0, |f| size(f));
    if user_size + size(&codex_md) > CODEX_LIMIT {
        notes.push(note(
            CODEX_AT,
            "Codex's rule files (yours plus this project's) are larger than its default limit of 32 KiB: the end may not be read.",
        ));
    }

    // OpenCode: AGENTS.md, and CLAUDE.md only in a folder without one
    // (opencode.ai/docs/rules, 2026-12-22).
    if agents_md.exists() {
        files.add(agents_md.clone(), OPENCODE);
    } else if own[0].is_file() {
        files.opencode_via_claude = true;
        notes.push(note(
            OPENCODE_AT,
            "OpenCode reads CLAUDE.md in this project because there is no AGENTS.md.",
        ));
        files.add(own[0].clone(), OPENCODE);
    }

    // Copilot CLI reads all of these and joins them.
    for name in [
        ".github/copilot-instructions.md",
        "AGENTS.md",
        "CLAUDE.md",
        ".claude/CLAUDE.md",
        "GEMINI.md",
    ] {
        files.add(r.join(name), COPILOT);
    }
    for name in [
        "AGENTS.md",
        "GEMINI.md",
        ".agents/AGENTS.md",
        ".agents/GEMINI.md",
    ] {
        files.add(r.join(name), ANTIGRAVITY);
    }
}

/// A CLAUDE.md that Claude Code would load for a session started in or
/// below `dir`, not counting the user's own file.
fn claude_md_in(l: &Layout, dir: &Path) -> bool {
    ["CLAUDE.md", ".claude/CLAUDE.md", "CLAUDE.local.md"]
        .iter()
        .map(|name| dir.join(name))
        .any(|f| f.is_file() && !l.user_claude_md.contains(&f))
}

/// The user asked Claude Code to load AGENTS.md next to CLAUDE.md. The
/// second id is the name the setting had before Claude Code 2.1.285.
fn reads_both_setting(claude: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(claude.join("settings.json")) else {
        return false;
    };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    ["cc-plugin-agents-md@builtin", "agents-md@builtin"]
        .iter()
        .any(|id| {
            json.pointer(&format!("/pluginConfigs/{id}/options/instructionFiles"))
                .and_then(|v| v.as_str())
                == Some("claude-md-and-agents-md")
        })
}

/// Whether `file` pulls in `target` with an `@path` import. Imports are
/// relative to the file that holds them and do not count inside code.
fn imports(file: &Path, target: &Path, home: &Path) -> bool {
    let Ok(Some(text)) = read_text(file, MAX_FILE) else {
        return false;
    };
    let dir = file.parent().unwrap_or(Path::new(""));
    sections::plain_lines(&text).iter().any(|line| {
        // Every second piece between backticks is inline code.
        line.split('`')
            .step_by(2)
            .flat_map(str::split_whitespace)
            .any(|word| {
                let Some(path) = word.strip_prefix('@').filter(|p| !p.is_empty()) else {
                    return false;
                };
                let full = match path.strip_prefix("~/") {
                    Some(rest) => home.join(rest),
                    None => dir.join(path),
                };
                tidy(&full) == target
            })
    })
}

/// Resolve `.` and `..` by name only (the file may not exist).
fn tidy(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Rule files kept as many small files. The agents read them; this table
/// only says that they are there.
fn split_rule_folders(l: &Layout) -> Vec<(usize, PathBuf, &'static str, u32)> {
    match &l.root {
        None => vec![
            (CLAUDE_AT, l.claude.join("rules"), ".md", 8),
            (
                COPILOT_AT,
                l.copilot.join("instructions"),
                ".instructions.md",
                8,
            ),
            (ANTIGRAVITY_AT, l.gemini.join("config/rules"), ".md", 1),
        ],
        Some(r) => vec![
            (CLAUDE_AT, r.join(".claude/rules"), ".md", 8),
            (
                COPILOT_AT,
                r.join(".github/instructions"),
                ".instructions.md",
                8,
            ),
            (ANTIGRAVITY_AT, r.join(".agents/rules"), ".md", 8),
        ],
    }
}

fn count_files(dir: &Path, suffix: &str, depth: u32) -> usize {
    crate::skills::sorted_entries(dir)
        .iter()
        .map(|p| {
            if p.is_dir() {
                if depth > 1 {
                    count_files(p, suffix, depth - 1)
                } else {
                    0
                }
            } else {
                usize::from(p.to_string_lossy().ends_with(suffix))
            }
        })
        .sum()
}

/// One section title across all files.
struct Entry {
    title: String,
    /// Normalized text, text as written, and who reads a file holding it.
    versions: Vec<(String, String, Mask)>,
    /// File, heading line, version.
    places: Vec<(PathBuf, usize, usize)>,
    /// A file that has this title twice.
    twice_in: Option<PathBuf>,
}

pub(super) fn scan(l: &Layout, notes: &mut Vec<Note>, extras: &mut Vec<Extra>) -> Rules {
    let mut files = Files::default();
    match &l.root {
        None => global(l, &mut files, notes),
        Some(r) => project(l, r, &mut files, notes),
    }

    let mut order: Vec<String> = Vec::new();
    let mut entries: HashMap<String, Entry> = HashMap::new();
    // Agents with a file whose sections could not be read: for them "not
    // there" is not known.
    let mut unsure: Mask = 0;
    for (path, readers) in &files.list {
        let text = match read_text(path, MAX_FILE) {
            Ok(Some(text)) => text,
            Ok(None) => continue,
            Err(why) => {
                unsure |= readers;
                extras.push(unmanaged(path, why));
                continue;
            }
        };
        if readers & ANTIGRAVITY != 0 && text.len() as u64 > ANTIGRAVITY_LIMIT {
            notes.push(note(
                ANTIGRAVITY_AT,
                format!(
                    "{} is larger than Antigravity's limit of 24,000 bytes for one rule file.",
                    file_name(path)
                ),
            ));
        }
        let parsed = sections::parse(&text);
        if let Some(why) = parsed.unmanaged {
            unsure |= readers;
            extras.push(unmanaged(path, why));
            continue;
        }
        if parsed.outside > 0 {
            extras.push(Extra {
                kind: "rules",
                agent: None,
                text: format!(
                    "{}: {} line{} outside the ## sections (not shown as rules).",
                    file_name(path),
                    parsed.outside,
                    if parsed.outside == 1 { "" } else { "s" }
                ),
                path: show(path),
            });
        }
        let mut here: HashSet<String> = HashSet::new();
        for s in &parsed.sections {
            let key = norm_title(&s.title);
            let entry = entries.entry(key.clone()).or_insert_with(|| {
                order.push(key.clone());
                Entry {
                    title: s.title.clone(),
                    versions: Vec::new(),
                    places: Vec::new(),
                    twice_in: None,
                }
            });
            if !here.insert(key) {
                entry.twice_in = Some(path.clone());
            }
            let body = &text[s.body.clone()];
            let norm = norm_body(body);
            let v = entry
                .versions
                .iter()
                .position(|v| v.0 == norm)
                .unwrap_or_else(|| {
                    entry.versions.push((norm, body.to_string(), 0));
                    entry.versions.len() - 1
                });
            entry.versions[v].2 |= readers;
            entry.places.push((path.clone(), s.line, v));
        }
    }

    for (agent, dir, suffix, depth) in split_rule_folders(l) {
        let n = count_files(&dir, suffix, depth);
        if n > 0 {
            extras.push(Extra {
                kind: "rules",
                agent: Some(AGENTS[agent].id),
                text: format!(
                    "{n} separate rule file{} that {} also reads (not managed here).",
                    if n == 1 { "" } else { "s" },
                    AGENTS[agent].name
                ),
                path: show(&dir),
            });
        }
    }

    let rows = order
        .iter()
        .filter_map(|key| entries.remove(key))
        .map(|e| row(e, &files, unsure))
        .collect();
    Rules {
        rows,
        locked: files.locked,
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn unmanaged(path: &Path, why: &str) -> Extra {
    Extra {
        kind: "rules",
        agent: None,
        text: format!("{} is not managed here: {why}.", file_name(path)),
        path: show(path),
    }
}

fn row(e: Entry, files: &Files, unsure: Mask) -> Row {
    let holders: Vec<Mask> = e.versions.iter().map(|v| v.2).collect();
    let main = main_variant(&holders);
    let cells = (0..AGENTS.len())
        .map(|a| {
            let on = holders[main] & bit(a) != 0;
            let other = holders
                .iter()
                .enumerate()
                .any(|(i, h)| i != main && h & bit(a) != 0);
            let mut c = cell(on, other, unsure & bit(a) != 0);
            if a == OPENCODE_AT && files.opencode_via_claude && (on || other) {
                c.via = Some("claude");
            }
            c.locked = files.locked[a].clone();
            c
        })
        .collect();
    let text = norm_body(&e.versions[main].1);
    Row {
        id: norm_title(&e.title),
        name: e.title,
        description: clip(
            text.lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("")
                .trim(),
            MAX_DESCRIPTION,
        ),
        cells,
        places: e
            .places
            .iter()
            .map(|(path, line, v)| Place {
                path: show(path),
                variant: renumber(*v, main),
                line: Some(*line),
                ..Place::default()
            })
            .collect(),
        source: None,
        read_only: e
            .twice_in
            .map(|p| format!("This title appears twice in {}.", file_name(&p))),
        body: Some(text),
    }
}

#[cfg(test)]
mod tests {
    use super::super::testutil::*;
    use super::*;

    fn scan_of(l: &Layout) -> (Rules, Vec<Note>, Vec<Extra>) {
        let (mut notes, mut extras) = (Vec::new(), Vec::new());
        let rules = scan(l, &mut notes, &mut extras);
        (rules, notes, extras)
    }

    fn has_note(notes: &[Note], agent: &str, part: &str) -> bool {
        notes
            .iter()
            .any(|n| n.agent == Some(agent) && n.text.contains(part))
    }

    #[test]
    fn global_rules_across_the_five_files() {
        let tmp = Tmp::new("ru-global");
        let home = tmp.home();
        put(
            &home.join(".claude/CLAUDE.md"),
            "@RTK.md\n\n# Global rules\n\n## Punctuation\n- Plain dash only.\n\n## Emoji\n- None.\n",
        );
        put(
            &home.join(".codex/AGENTS.md"),
            "## punctuation\n\n- Plain dash only.   \n",
        );
        put(
            &home.join(".config/opencode/AGENTS.md"),
            "## Emoji\n- Sometimes.\n",
        );
        put(
            &home.join(".copilot/copilot-instructions.md"),
            "## Emoji\n- None.\n",
        );
        put(&home.join(".gemini/GEMINI.md"), "");
        put(
            &home.join(".gemini/config/AGENTS.md"),
            "## Punctuation\n- Plain dash only.\n",
        );

        let (rules, notes, extras) = scan_of(&tmp.global());
        let names: Vec<&str> = rules.rows.iter().map(|r| r.name.as_str()).collect();
        // File order, then section order; titles match whatever their case.
        assert_eq!(names, ["Punctuation", "Emoji"]);
        let p = find(&rules.rows, "Punctuation");
        assert_eq!(states(p), ["on", "on", "off", "off", "on"]);
        assert_eq!(p.body.as_deref(), Some("- Plain dash only."));
        assert_eq!(p.description, "- Plain dash only.");
        assert_eq!(p.places.len(), 3);
        assert_eq!(p.places[0].line, Some(5));
        // Two agents hold "None.", one holds another text.
        let e = find(&rules.rows, "Emoji");
        assert_eq!(states(e), ["on", "off", "differs", "on", "off"]);
        assert!(e
            .cells
            .iter()
            .all(|c| c.via.is_none() && c.locked.is_none()));
        assert!(notes.is_empty());
        // "@RTK.md" and "# Global rules" are outside the sections.
        assert_eq!(extras.len(), 1);
        assert!(extras[0].text.starts_with("CLAUDE.md: 2 lines outside"));
    }

    #[test]
    fn opencode_falls_back_to_claude_codes_file() {
        let tmp = Tmp::new("ru-fallback");
        let home = tmp.home();
        put(&home.join(".claude/CLAUDE.md"), "## Style\n- Short.\n");

        let (rules, notes, _) = scan_of(&tmp.global());
        let style = find(&rules.rows, "Style");
        assert_eq!(states(style), ["on", "off", "on", "off", "off"]);
        assert_eq!(style.cells[2].via, Some("claude"));
        assert!(has_note(&notes, "opencode", "no rule file of its own"));

        // Its own file, even an empty one, ends the fallback.
        put(&home.join(".config/opencode/AGENTS.md"), "");
        let (rules, notes, _) = scan_of(&tmp.global());
        let style = find(&rules.rows, "Style");
        assert_eq!(states(style), ["on", "off", "off", "off", "off"]);
        assert!(style.cells[2].via.is_none() && notes.is_empty());
    }

    #[test]
    fn a_codex_override_wins_and_locks_the_column() {
        let tmp = Tmp::new("ru-override");
        let home = tmp.home();
        put(&home.join(".codex/AGENTS.md"), "## Normal\n- a\n");
        // An override with only blank space does not count.
        put(&home.join(".codex/AGENTS.override.md"), "  \n");
        let (rules, notes, _) = scan_of(&tmp.global());
        assert_eq!(
            states(find(&rules.rows, "Normal")),
            ["off", "on", "off", "off", "off"]
        );
        assert!(rules.locked[1].is_none() && notes.is_empty());

        put(
            &home.join(".codex/AGENTS.override.md"),
            "## Temporary\n- b\n",
        );
        let (rules, notes, _) = scan_of(&tmp.global());
        let names: Vec<&str> = rules.rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Temporary"]);
        assert!(rules.locked[1]
            .as_deref()
            .unwrap()
            .contains("AGENTS.override.md"));
        assert!(rules.rows[0].cells[1].locked.is_some() && rules.rows[0].cells[0].locked.is_none());
        assert!(has_note(&notes, "codex", "AGENTS.override.md"));
    }

    #[test]
    fn files_that_cannot_be_managed_make_their_cells_unknown() {
        let tmp = Tmp::new("ru-unmanaged");
        let home = tmp.home();
        put(
            &home.join(".claude/CLAUDE.md"),
            "Rules\n=====\n\n## Style\n- a\n",
        );
        put(
            &home.join(".codex/AGENTS.md"),
            "## Style\n- a\n## Twice\n- 1\n## twice\n- 2\n",
        );
        std::fs::create_dir_all(home.join(".copilot")).unwrap();
        std::fs::write(
            home.join(".copilot/copilot-instructions.md"),
            [b'#', 0xff, 0xfe],
        )
        .unwrap();

        let (rules, _, extras) = scan_of(&tmp.global());
        // Claude Code (and OpenCode, which reads its file) and Copilot CLI
        // may or may not have it.
        assert_eq!(
            states(find(&rules.rows, "Style")),
            ["unknown", "on", "unknown", "unknown", "off"]
        );
        assert!(extras.iter().any(|e| e
            .text
            .contains("CLAUDE.md is not managed here: it uses underlined headings")));
        assert!(extras.iter().any(|e| e
            .text
            .contains("copilot-instructions.md is not managed here: it is not UTF-8")));
        // A title that appears twice in one file is shown, not managed.
        let twice = find(&rules.rows, "Twice");
        assert!(twice
            .read_only
            .as_deref()
            .unwrap()
            .contains("twice in AGENTS.md"));
        assert_eq!(twice.places.len(), 2);
        assert!(find(&rules.rows, "Style").read_only.is_none());
    }

    #[test]
    fn size_limits_and_split_rule_folders() {
        let tmp = Tmp::new("ru-limits");
        let home = tmp.home();
        put(
            &home.join(".codex/AGENTS.md"),
            &format!("## Big\n{}\n", "x".repeat(33_000)),
        );
        put(
            &home.join(".gemini/GEMINI.md"),
            &format!("## Big\n{}\n", "y".repeat(24_500)),
        );
        put(
            &home.join(".claude/rules/go.md"),
            "---\npaths: '**/*.go'\n---\ntext\n",
        );
        put(&home.join(".claude/rules/deep/ts.md"), "text\n");
        put(&home.join(".claude/rules/notes.txt"), "not a rule\n");
        put(
            &home.join(".copilot/instructions/a.instructions.md"),
            "text\n",
        );
        put(&home.join(".copilot/instructions/readme.md"), "not one\n");

        let (_, notes, extras) = scan_of(&tmp.global());
        assert!(has_note(&notes, "codex", "32 KiB"));
        assert!(has_note(&notes, "antigravity", "GEMINI.md is larger"));
        let of = |agent: &str| {
            extras
                .iter()
                .find(|e| e.agent == Some(agent))
                .map(|e| e.text.as_str())
        };
        assert!(of("claude").unwrap().starts_with("2 separate rule files"));
        assert!(of("copilot").unwrap().starts_with("1 separate rule file "));
        assert!(of("antigravity").is_none());
    }

    #[test]
    fn project_without_claude_md_shares_agents_md_with_everyone() {
        let tmp = Tmp::new("ru-proj1");
        let root = tmp.0.join("proj");
        put(&root.join("AGENTS.md"), "## Build\n- pnpm build\n");
        // The user's own CLAUDE.md is above the project but is not a
        // project file.
        put(&tmp.home().join(".claude/CLAUDE.md"), "## Mine\n- x\n");
        let l = Layout::new(&tmp.home(), Some(&root), &|_| None);
        let (rules, notes, _) = scan_of(&l);
        assert_eq!(rules.rows.len(), 1);
        assert_eq!(
            states(find(&rules.rows, "Build")),
            ["on", "on", "on", "on", "on"]
        );
        assert!(notes.is_empty());
    }

    #[test]
    fn project_with_claude_md_needs_an_import_or_the_setting() {
        let tmp = Tmp::new("ru-proj2");
        let root = tmp.0.join("proj");
        put(&root.join("AGENTS.md"), "## Build\n- pnpm build\n");
        put(
            &root.join("CLAUDE.md"),
            "## Claude only\n- x\n\n```\n@AGENTS.md\n```\nSee `@AGENTS.md`.\n",
        );
        let l = tmp.project();

        // An import inside code does not count.
        let (rules, notes, _) = scan_of(&l);
        assert_eq!(
            states(find(&rules.rows, "Build")),
            ["off", "on", "on", "on", "on"]
        );
        // Copilot CLI reads CLAUDE.md in a project; OpenCode does not while
        // AGENTS.md exists.
        assert_eq!(
            states(find(&rules.rows, "Claude only")),
            ["on", "off", "off", "on", "off"]
        );
        assert!(has_note(&notes, "claude", "does not read AGENTS.md"));

        // With the import line.
        put(
            &root.join("CLAUDE.md"),
            "@AGENTS.md\n\n## Claude only\n- x\n",
        );
        let (rules, notes, _) = scan_of(&l);
        assert_eq!(
            states(find(&rules.rows, "Build")),
            ["on", "on", "on", "on", "on"]
        );
        assert!(notes.is_empty());

        // Without it, but with the user's setting.
        put(&root.join("CLAUDE.md"), "## Claude only\n- x\n");
        put(
            &tmp.home().join(".claude/settings.json"),
            r#"{"pluginConfigs":{"cc-plugin-agents-md@builtin":{"options":{"instructionFiles":"claude-md-and-agents-md"}}}}"#,
        );
        let (rules, _, _) = scan_of(&l);
        assert_eq!(
            states(find(&rules.rows, "Build")),
            ["on", "on", "on", "on", "on"]
        );
    }

    #[test]
    fn a_claude_md_above_the_project_counts() {
        let tmp = Tmp::new("ru-proj3");
        let root = tmp.0.join("work/proj");
        put(&root.join("AGENTS.md"), "## Build\n- x\n");
        put(&tmp.0.join("work/CLAUDE.md"), "## Team\n- y\n");
        let l = Layout::new(&tmp.home(), Some(&root), &|_| None);
        let (rules, notes, _) = scan_of(&l);
        // Only the project's own files are rows.
        assert_eq!(rules.rows.len(), 1);
        assert_eq!(
            states(find(&rules.rows, "Build")),
            ["off", "on", "on", "on", "on"]
        );
        assert!(has_note(&notes, "claude", "does not read AGENTS.md"));

        // An import from `.claude/CLAUDE.md` is relative to that folder.
        put(&root.join(".claude/CLAUDE.md"), "@../AGENTS.md\n");
        let (rules, _, _) = scan_of(&l);
        assert_eq!(states(find(&rules.rows, "Build"))[0], "on");
    }

    #[test]
    fn project_opencode_reads_claude_md_only_without_agents_md() {
        let tmp = Tmp::new("ru-proj4");
        let root = tmp.0.join("proj");
        put(&root.join("CLAUDE.md"), "## Style\n- a\n");
        put(&root.join("GEMINI.md"), "## Style\n- a\n");
        let (rules, notes, _) = scan_of(&tmp.project());
        let style = find(&rules.rows, "Style");
        assert_eq!(states(style), ["on", "off", "on", "on", "on"]);
        assert_eq!(style.cells[2].via, Some("claude"));
        assert!(has_note(&notes, "opencode", "no AGENTS.md"));
    }

    #[test]
    fn tidy_resolves_dots() {
        assert_eq!(tidy(Path::new("/a/b/../c/./d.md")), Path::new("/a/c/d.md"));
        assert_eq!(
            tidy(Path::new("/a/.claude/../AGENTS.md")),
            Path::new("/a/AGENTS.md")
        );
    }
}
