//! Keyboard shortcuts: every command by VS Code's name for it, and the person's own keybindings.json over the built-in keys.
use crate::{config, editor::{self, *}, terminal::*, workspace::*};
use gpui::{Action, App, Global, KeyBinding, KeyBindingContextPredicate, KeyBindingMetaIndex};
use serde_json::Value;
use std::{ops::Range, path::PathBuf, rc::Rc};

pub fn path() -> PathBuf { config::data_dir().join("keybindings.json") }

pub struct Cmd { pub id: &'static str, pub title: &'static str, pub act: Box<dyn Action>, /// Where it works, when that isn't everywhere.
    pub ctx: Option<&'static str>, /// Listed in the command palette.
    pub listed: bool }

const FULL: Option<&str> = Some("Editor && full");
const ANY: Option<&str> = Some("Editor");
const NOT_TERM: Option<&str> = Some("Workspace && !Terminal");
const TERM: Option<&str> = Some("Terminal");

pub fn commands() -> Vec<Cmd> {
    let mut v = vec![];
    macro_rules! c { ($ctx:expr, $listed:expr => $($id:literal $t:literal $a:expr),* $(,)?) => { $(v.push(Cmd { id: $id, title: $t, act: Box::new($a), ctx: $ctx, listed: $listed });)* } }
    c![None, true => "workbench.action.files.newUntitledFile" "File: New File" NewFile, "workbench.action.newWindow" "File: New Window" NewWindow, "workbench.action.files.openFolder" "File: Open Folder…" OpenFolder, "workbench.action.files.openFile" "File: Open File…" OpenFile,
        "workbench.action.openRecent" "File: Open Recent…" OpenRecent, "workbench.action.files.save" "File: Save" Save, "workbench.action.files.saveAs" "File: Save As…" SaveAs, "saveAll" "File: Save All" SaveAll, "workbench.action.closeFolder" "File: Close Folder" CloseFolder, "revealFileInOS" "File: Reveal in Finder" RevealInFinder,
        "workbench.action.addRootFolder" "Workspaces: Add Folder to Workspace…" AddFolder, "workbench.action.saveWorkspaceAs" "Workspaces: Save Workspace As…" SaveWorkspace,
        "workbench.action.closeActiveEditor" "View: Close Editor" CloseTab, "workbench.action.closeOtherEditors" "View: Close Other Editors" CloseOthers, "workbench.action.reopenClosedEditor" "View: Reopen Closed Editor" ReopenTab, "workbench.action.nextEditor" "View: Open Next Editor" NextTab, "workbench.action.previousEditor" "View: Open Previous Editor" PrevTab, "workbench.action.splitEditor" "View: Split Editor Right" SplitRight,
        "workbench.view.explorer" "View: Show Explorer" ShowExplorer, "workbench.view.search" "View: Show Search" ShowSearch, "workbench.view.scm" "View: Show Source Control" ShowGit, "workbench.view.extensions" "View: Show Extensions" ShowExtensions, "workbench.view.debug" "View: Show Run and Debug" ShowRun];
    c![NOT_TERM, true => "workbench.action.debug.start" "Debug: Start or Continue" DebugGo, "workbench.action.debug.stop" "Debug: Stop" DebugStop, "workbench.action.debug.restart" "Debug: Restart" DebugRestart, "workbench.action.debug.pause" "Debug: Pause" DebugPause, "workbench.action.debug.stepOver" "Debug: Step Over" StepOver, "workbench.action.debug.stepInto" "Debug: Step Into" StepInto, "workbench.action.debug.stepOut" "Debug: Step Out" StepOut, "editor.debug.action.toggleBreakpoint" "Debug: Toggle Breakpoint" ToggleBreak];
    c![None, true => "workbench.action.debug.selectandstart" "Debug: Choose What to Debug…" PickLaunch, "workbench.action.debug.configure" "Debug: Open launch.json" EditLaunch,
        "workbench.action.tasks.runTask" "Tasks: Run Task…" RunTask(None), "workbench.action.tasks.build" "Tasks: Run Build Task" BuildTask, "workbench.action.tasks.test" "Tasks: Run Test Task" TestTask, "workbench.action.tasks.reRunTask" "Tasks: Rerun Last Task" RerunTask, "workbench.action.tasks.terminate" "Tasks: Terminate Task" StopTask, "workbench.action.tasks.configureTaskRunner" "Tasks: Open tasks.json" EditTasks,
        "workbench.action.toggleSidebarVisibility" "View: Toggle Side Bar" ToggleSide, "workbench.action.togglePanel" "View: Toggle Panel" TogglePanel, "workbench.actions.view.problems" "View: Problems" ShowProblems, "kalpa.fixAllProblems" "Fix All Problems with Claude" FixAll, "workbench.action.output.toggleOutput" "View: Output" ShowOutput, "workbench.debug.action.toggleRepl" "View: Debug Console" ShowDebug,
        "editor.action.toggleMinimap" "View: Toggle Minimap" ToggleMap, "workbench.action.zoomIn" "View: Zoom In" ZoomIn, "workbench.action.zoomOut" "View: Zoom Out" ZoomOut, "workbench.action.zoomReset" "View: Reset Zoom" ZoomReset];
    c![FULL, true => "editor.action.toggleWordWrap" "View: Toggle Word Wrap" WordWrap];
    c![None, true => "workbench.action.terminal.toggleTerminal" "Terminal: Toggle Terminal" ToggleTerminal, "workbench.action.terminal.new" "Terminal: Create New Terminal" NewTerminal,
        "claude-vscode.focus" "Claude Code: Focus" FocusClaude, "workbench.action.toggleAuxiliaryBar" "Claude Code: Toggle Panel" ToggleClaude, "claude-vscode.newConversation" "Claude Code: New Conversation" NewClaude, "claude-vscode.editor.open" "Claude Code: Open in New Tab" ClaudeTab, "claude-vscode.insertAtMention" "Claude Code: Mention File or Selection" AskSelection,
        "workbench.action.quickOpen" "Go to File…" QuickOpen, "workbench.action.gotoLine" "Go to Line…" GoToLine, "workbench.action.gotoSymbol" "Go to Symbol in Editor…" GoToSymbol, "workbench.action.showAllSymbols" "Go to Symbol in Workspace…" AllSymbols];
    c![FULL, true => "editor.action.revealDefinition" "Go to Definition" Definition, "editor.action.marker.nextInFiles" "Go to Next Problem" NextProblem, "editor.action.goToReferences" "Go to References" References, "editor.action.rename" "Rename Symbol" Rename, "editor.action.quickFix" "Quick Fix…" QuickFix, "editor.action.triggerParameterHints" "Show Parameter Hints" Signature];
    c![None, true => "workbench.action.selectTheme" "Preferences: Color Theme" PickTheme, "workbench.action.selectIconTheme" "Preferences: File Icon Theme" PickIcons, "workbench.action.openSettings" "Preferences: Open Settings" OpenSettings, "workbench.action.openSettingsJson" "Preferences: Open Settings (JSON)" OpenSettingsFile,
        "workbench.action.openGlobalKeybindings" "Preferences: Open Keyboard Shortcuts" OpenKeys, "workbench.action.openGlobalKeybindingsFile" "Preferences: Open Keyboard Shortcuts (JSON)" OpenKeysFile,
        "workbench.action.editor.changeLanguageMode" "Change Language Mode" PickLanguage, "git.checkout" "Git: Switch Branch…" PickBranch, "git.viewHistory" "Git: Show History" GitHistory, "git.viewFileHistory" "Git: Show File History" FileHistory, "kalpa.git.stashes" "Git: Show Stashes" GitStashes, "git.stash" "Git: Stash Changes…" GitStash, "git.commitAmend" "Git: Amend Last Commit" GitAmend, "git.undoCommit" "Git: Undo Last Commit" GitUndo, "git.clone" "Git: Clone Repository…" GitClone, "git.blame.toggleEditorDecoration" "Git: Show or Hide Line Authors" ToggleBlame,
        "kalpa.installTools" "Install Language Tools…" InstallTools, "kalpa.importFromVsCode" "Extensions: Import from VS Code" ImportVsCode, "workbench.extensions.action.installVSIX" "Extensions: Install from VSIX…" InstallVsix];
    c![FULL, true => "editor.action.formatDocument" "Format Document" FormatDoc, "editor.action.formatSelection" "Format Selection" FormatPart, "tailwindCSS.sortSelection" "Tailwind CSS: Sort Selection" SortClasses, "eslint.executeAutofix" "ESLint: Fix all auto-fixable Problems" FixLint, "actions.find" "Find" Find, "editor.action.startFindReplaceAction" "Replace" Replace, "editor.foldAll" "Fold All" FoldAll, "editor.unfoldAll" "Unfold All" UnfoldAll, "editor.action.commentLine" "Toggle Line Comment" ToggleComment, "editor.action.selectHighlights" "Select All Matches" AllMatches];
    c![None, true => "workbench.action.openWalkthrough" "Help: Welcome" Welcome, "workbench.action.showAboutDialog" "Help: About Kalpa Code" About, "update.checkForUpdate" "Check for Updates…" CheckUpdates];
    c![None, false => "workbench.action.showCommands" "Show All Commands" Commands, "workbench.action.closeWindow" "Close Window" CloseWindow, "workbench.action.quit" "Quit Kalpa Code" crate::Quit, "kalpa.minimize" "Minimize Window" crate::Minimize, "workbench.action.toggleFullScreen" "Toggle Full Screen" crate::FullScreen, "kalpa.hide" "Hide Kalpa Code" crate::Hide, "kalpa.hideOthers" "Hide Other Apps" crate::HideOthers];
    c![FULL, false => "editor.action.insertLineAfter" "Insert Line Below" NewlineBelow, "editor.action.insertLineBefore" "Insert Line Above" NewlineAbove, "editor.action.blockComment" "Toggle Block Comment" BlockComment, "editor.action.moveLinesUpAction" "Move Line Up" LineUp, "editor.action.moveLinesDownAction" "Move Line Down" LineDown, "editor.action.copyLinesUpAction" "Copy Line Up" CopyLineUp, "editor.action.copyLinesDownAction" "Copy Line Down" CopyLineDown,
        "editor.action.deleteLines" "Delete Line" DeleteLine, "editor.action.addSelectionToNextFindMatch" "Add Next Match to Selection" NextMatch, "editor.action.insertCursorAbove" "Add Cursor Above" CursorAbove, "editor.action.insertCursorBelow" "Add Cursor Below" CursorBelow, "expandLineSelection" "Select Line" SelectLine, "editor.action.jumpToBracket" "Go to Bracket" JumpBracket,
        "editor.action.nextMatchFindAction" "Find Next" FindNext, "editor.action.previousMatchFindAction" "Find Previous" FindPrev, "editor.fold" "Fold" Fold, "editor.unfold" "Unfold" Unfold, "editor.action.triggerSuggest" "Show Suggestions" Complete, "editor.action.showHover" "Show Hover" Hover];
    c![ANY, false => "undo" "Undo" Undo, "redo" "Redo" Redo, "editor.action.clipboardCutAction" "Cut" Cut, "editor.action.clipboardCopyAction" "Copy" Copy, "editor.action.clipboardPasteAction" "Paste" Paste, "editor.action.selectAll" "Select All" SelectAll,
        "tab" "Indent" editor::Tab, "outdent" "Outdent" Outdent, "deleteLeft" "Delete Left" Backspace, "deleteRight" "Delete Right" Delete, "deleteWordLeft" "Delete Word Left" DeleteWord, "deleteWordRight" "Delete Word Right" DeleteWordRight, "deleteAllLeft" "Delete to Start of Line" DeleteToStart, "lineBreakInsert" "Insert Line Break" HardNewline, "kalpa.enter" "Enter" Newline, "kalpa.escape" "Escape" Escape,
        "cursorLeft" "Cursor Left" Left, "cursorRight" "Cursor Right" Right, "cursorUp" "Cursor Up" Up, "cursorDown" "Cursor Down" Down, "cursorLeftSelect" "Select Left" SelLeft, "cursorRightSelect" "Select Right" SelRight, "cursorUpSelect" "Select Up" SelUp, "cursorDownSelect" "Select Down" SelDown,
        "cursorWordLeft" "Cursor Word Left" WordLeft, "cursorWordEndRight" "Cursor Word Right" WordRight, "cursorWordLeftSelect" "Select Word Left" SelWordLeft, "cursorWordEndRightSelect" "Select Word Right" SelWordRight,
        "cursorHome" "Cursor Line Start" Home, "cursorEnd" "Cursor Line End" End, "cursorHomeSelect" "Select to Line Start" SelHome, "cursorEndSelect" "Select to Line End" SelEnd, "cursorTop" "Cursor File Start" DocStart, "cursorBottom" "Cursor File End" DocEnd, "cursorTopSelect" "Select to File Start" SelDocStart, "cursorBottomSelect" "Select to File End" SelDocEnd,
        "cursorPageUp" "Cursor Page Up" PageUp, "cursorPageDown" "Cursor Page Down" PageDown, "cursorPageUpSelect" "Select Page Up" SelPageUp, "cursorPageDownSelect" "Select Page Down" SelPageDown];
    c![TERM, false => "workbench.action.terminal.copySelection" "Terminal: Copy" TermCopy, "workbench.action.terminal.paste" "Terminal: Paste" TermPaste, "workbench.action.terminal.clear" "Terminal: Clear" TermClear, "kalpa.terminal.tab" "Terminal: Send Tab" TermKeyTab, "kalpa.terminal.backTab" "Terminal: Send Shift Tab" TermKeyBackTab];
    c![None, true => "workbench.action.restartExtensionHost" "Developer: Restart Extension Host" RestartPlugins, "eslint.restart" "ESLint: Restart ESLint Server" RestartLint];
    if !MAC { for c in &mut v { if c.id == "revealFileInOS" { c.title = "File: Show in Folder"; } } }
    v.extend(crate::plugins::commands().into_iter().map(|(id, title)| Cmd { id, title, act: Box::new(RunPlugin(id)), ctx: None, listed: true }));
    v
}
/// Other names VS Code has for something here.
fn alias(id: &str) -> &str {
    match id {
        "workbench.action.files.newFile" | "welcome.showNewFileEntries" => "workbench.action.files.newUntitledFile",
        "workbench.action.files.openFileFolder" => "workbench.action.files.openFolder",
        "workbench.action.files.saveAll" => "saveAll",
        "workbench.action.nextEditorInGroup" | "workbench.action.quickOpenNextRecentlyUsedEditorInGroup" => "workbench.action.nextEditor",
        "workbench.action.previousEditorInGroup" | "workbench.action.quickOpenLeastRecentlyUsedEditorInGroup" => "workbench.action.previousEditor",
        "workbench.action.findInFiles" => "workbench.view.search",
        "workbench.action.debug.continue" | "workbench.action.debug.run" => "workbench.action.debug.start",
        "workbench.panel.output.focus" => "workbench.action.output.toggleOutput",
        "workbench.panel.repl.view.focus" => "workbench.debug.action.toggleRepl",
        "workbench.action.terminal.focus" => "workbench.action.terminal.toggleTerminal",
        "claude-vscode.sidebar.open" => "claude-vscode.focus",
        "editor.action.goToDeclaration" => "editor.action.revealDefinition",
        "editor.action.marker.next" => "editor.action.marker.nextInFiles",
        "editor.action.referenceSearch.trigger" | "references-view.findReferences" => "editor.action.goToReferences",
        "editor.action.indentLines" => "tab",
        "editor.action.outdentLines" => "outdent",
        "cursorWordRight" | "cursorWordStartRight" => "cursorWordEndRight",
        id => id,
    }
}

/// One press: control, option, shift, command, and the key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Press { pub ctrl: bool, pub alt: bool, pub shift: bool, pub cmd: bool, pub key: String }
/// macOS says which sign Shift made and leaves Shift out, except with letters and named keys.
const SHIFTED: [(&str, &str); 21] = [("`", "~"), ("1", "!"), ("2", "@"), ("3", "#"), ("4", "$"), ("5", "%"), ("6", "^"), ("7", "&"), ("8", "*"), ("9", "("), ("0", ")"), ("-", "_"), ("=", "+"), ("[", "{"), ("]", "}"), ("\\", "|"), (";", ":"), ("'", "\""), (",", "<"), (".", ">"), ("/", "?")];
impl Press {
    pub fn of(k: &gpui::Keystroke) -> Press { Press { ctrl: k.modifiers.control, alt: k.modifiers.alt, shift: k.modifiers.shift, cmd: k.modifiers.platform, key: k.key.clone() }.plain() }
    fn plain(mut self) -> Press { if self.shift && let Some(s) = SHIFTED.iter().find(|s| s.0 == self.key) { self.shift = false; self.key = s.1.into(); } self }
    /// As it is on the keyboard, with Shift.
    fn full(&self) -> Press { let mut p = self.clone(); if let Some(s) = SHIFTED.iter().find(|s| s.1 == p.key) { p.shift = true; p.key = s.0.into(); } p }
    fn gpui(&self) -> String { let mut s = String::new(); for (on, t) in [(self.ctrl, "ctrl-"), (self.alt, "alt-"), (self.shift, "shift-"), (self.cmd, "cmd-")] { if on { s += t; } } s + &self.key }
    fn code(&self) -> String { let p = self.full(); let mut s = String::new(); for (on, t) in [(p.ctrl, "ctrl+"), (p.shift, "shift+"), (p.alt, "alt+"), (p.cmd, "cmd+")] { if on { s += t; } } s + &p.key }
    pub fn show(&self) -> String {
        let p = self.full();
        if !MAC { return p.words(); }
        let mut s = String::new();
        for (on, c) in [(p.ctrl, "⌃"), (p.alt, "⌥"), (p.shift, "⇧"), (p.cmd, "⌘")] { if on { s.push_str(c); } }
        s + &match &*p.key { "right" => "→".into(), "left" => "←".into(), "up" => "↑".into(), "down" => "↓".into(), "enter" => "↩".into(), "tab" => "⇥".into(), "escape" => "esc".into(), "backspace" => "⌫".into(), "delete" => "⌦".into(), "space" => "Space".into(), k => k.to_uppercase() }
    }
    /// As it is written on the keyboards of PCs.
    fn words(&self) -> String {
        let mut s = String::new();
        for (on, t) in [(self.ctrl, "Ctrl+"), (self.shift, "Shift+"), (self.alt, "Alt+"), (self.cmd, if cfg!(windows) { "Win+" } else { "Super+" })] { if on { s += t; } }
        let k = &self.key;
        s + &k[..1].to_uppercase() + &k[1..]
    }
    /// What a shortcut of the Mac is on a PC, or nothing if it has no place there.
    fn on_a_pc(&self, editing: bool, terminal: bool) -> Option<Press> {
        let mut p = self.full();
        let plain = !p.alt && !p.shift;
        let arrow = matches!(&*p.key, "left" | "right" | "up" | "down");
        if p.cmd {
            if p.ctrl || !p.alt && matches!(&*p.key, "h" | "m" | "backspace" | "g") || p.alt && p.key == "h" || !p.alt && matches!(&*p.key, "left" | "right") { return None; }
            // Programs in a terminal need Control for themselves.
            if terminal { p.shift = true; }
            if !p.alt && arrow { p.key = if p.key == "up" { "home" } else { "end" }.into(); }
            (p.cmd, p.ctrl) = (false, true);
        } else if p.ctrl {
            // Those of Emacs, which every text field of a Mac has.
            if editing && plain && matches!(&*p.key, "b" | "f" | "p" | "n" | "a" | "e" | "d" | "h") { return None; }
        } else if p.alt && editing && matches!(&*p.key, "left" | "right" | "backspace" | "delete") { (p.alt, p.ctrl) = (false, true); }
        Some(p.plain())
    }
    /// Reads `shift+cmd+p`.
    fn read(t: &str) -> Option<Press> {
        let t = t.to_lowercase();
        let (mods, key) = if t == "+" { ("", "+") } else if let Some(m) = t.strip_suffix("++") { (m, "+") } else { t.rsplit_once('+').unwrap_or(("", &t)) };
        let mut p = Press { ctrl: false, alt: false, shift: false, cmd: false, key: String::new() };
        for m in mods.split('+').filter(|m| !m.is_empty()) { match m { "ctrl" => p.ctrl = true, "alt" | "option" => p.alt = true, "shift" => p.shift = true, "cmd" | "meta" | "win" => p.cmd = true, _ => return None } }
        // A key by its place on the keyboard, such as [BracketLeft].
        let place = key.strip_prefix('[').and_then(|k| k.strip_suffix(']')).filter(|k| !k.is_empty());
        p.key = match place.unwrap_or(key) {
            "bracketleft" if place.is_some() => "[", "bracketright" if place.is_some() => "]", "backslash" if place.is_some() => "\\", "slash" if place.is_some() => "/", "minus" if place.is_some() => "-", "equal" if place.is_some() => "=", "comma" if place.is_some() => ",", "period" if place.is_some() => ".", "semicolon" if place.is_some() => ";", "quote" if place.is_some() => "'", "backquote" if place.is_some() => "`",
            k if place.is_some() => k.strip_prefix("key").or(k.strip_prefix("digit")).or(k.strip_prefix("arrow")).unwrap_or(k),
            "numpad_add" => "+", "numpad_subtract" => "-", "numpad_multiply" => "*", "numpad_divide" => "/", "numpad_decimal" => ".",
            k => k.strip_prefix("numpad").filter(|n| n.len() == 1).unwrap_or(k),
        }.into();
        let named = ["left", "right", "up", "down", "enter", "tab", "escape", "backspace", "delete", "insert", "space", "home", "end", "pageup", "pagedown"].contains(&&*p.key) || p.key.strip_prefix('f').is_some_and(|n| n.parse::<u8>().is_ok_and(|n| (1..=24).contains(&n)));
        (named || p.key.chars().count() == 1).then(|| p.plain())
    }
}
const MAC: bool = cfg!(target_os = "macos");
/// The built-in shortcuts as they are on a PC.
fn for_pc(built: Vec<KeyBinding>, cx: &App) -> Vec<KeyBinding> {
    let mut v: Vec<KeyBinding> = built.iter().filter_map(|b| {
        let ctx = b.predicate().map(|p| p.to_string()).unwrap_or_default();
        let on_pc: Keys = keys_of(b).iter().map(|p| p.on_a_pc(ctx.contains("Editor"), ctx == "Terminal")).collect::<Option<_>>()?;
        // One letter with Control belongs to the terminal while that is in use.
        let free = ctx.is_empty() && on_pc[0].ctrl && !on_pc[0].shift && !on_pc[0].alt && on_pc[0].key.len() == 1;
        let on = if free { KeyBindingContextPredicate::parse("!Terminal").ok().map(Rc::new) } else { b.predicate() };
        KeyBinding::load(&on_pc.iter().map(Press::gpui).collect::<Vec<_>>().join(" "), b.action().boxed_clone(), on, false, None, cx).ok()
    }).collect();
    v.extend([KeyBinding::new("ctrl-y", Redo, ANY), KeyBinding::new("ctrl-h", Replace, FULL)]);
    v
}
/// A hint with the shortcuts in it written as they are on this system.
pub fn local(t: gpui::SharedString) -> gpui::SharedString { if MAC || !t.contains(['⌘', '⌃', '⌥', '⇧']) { t } else { spelled(&t).into() } }
fn spelled(t: &str) -> String {
    let (mut out, mut held) = (String::new(), [false; 3]);
    for c in t.chars() {
        match c { '⌘' | '⌃' => held[0] = true, '⇧' => held[1] = true, '⌥' => held[2] = true, c => { for (on, n) in held.iter_mut().zip(["Ctrl+", "Shift+", "Alt+"]) { if std::mem::take(on) { out += n; } } out.push(c); } }
    }
    out
}
pub type Keys = Vec<Press>;
pub fn read_keys(t: &str) -> Option<Keys> { let v: Option<Keys> = t.split_whitespace().map(Press::read).collect(); v.filter(|v| !v.is_empty()) }
pub fn show(k: &[Press]) -> String { k.iter().map(Press::show).collect::<Vec<_>>().join(" ") }
fn code(k: &[Press]) -> String { k.iter().map(Press::code).collect::<Vec<_>>().join(" ") }
fn keys_of(b: &KeyBinding) -> Keys { b.keystrokes().iter().map(|k| { let m = k.modifiers(); Press { ctrl: m.control, alt: m.alt, shift: m.shift, cmd: m.platform, key: k.key().into() }.plain() }).collect() }

/// VS Code's `when`, as far as there is something here to match it. Each entry is one way for it to be true.
fn when(t: &str) -> Option<Vec<String>> {
    let v: Vec<String> = t.split("||").filter_map(|part| {
        let mut on: Vec<&str> = vec![];
        for a in part.split("&&").map(str::trim) {
            on.push(match a {
                "editorTextFocus" | "editorFocus" => "Editor && full",
                "textInputFocus" | "inputFocus" => "Editor",
                "terminalFocus" => "Terminal",
                "!terminalFocus" => "!Terminal",
                "!editorTextFocus" | "!editorFocus" | "!textInputFocus" | "!inputFocus" => "!Editor",
                // Always so here, or something that makes no difference.
                "!editorReadonly" | "editorIsOpen" | "!inDebugRepl" | "!isInDiffEditor" | "!accessibilityModeEnabled" | "true" | "!inChat" => continue,
                _ => return None,
            });
        }
        Some(on.join(" && "))
    }).collect();
    (!v.is_empty()).then_some(v)
}

/// A line of keybindings.json. `off` is for a command written with a minus, which takes a built-in key away.
#[derive(Clone, Debug, PartialEq)]
pub struct Rule { pub id: String, pub off: bool, pub keys: Keys, when: Option<String>, args: Value }
fn rule(v: &Value) -> Result<Rule, String> {
    let id = v["command"].as_str().unwrap_or("");
    let (off, id) = match id.strip_prefix('-') { Some(i) => (true, i), None => (false, id) };
    let k = v["key"].as_str().unwrap_or("");
    let on = if off && k.is_empty() { vec![] } else { read_keys(k).ok_or_else(|| format!("“{k}” isn't a key this app knows"))? };
    Ok(Rule { id: alias(id).into(), off, keys: on, when: v["when"].as_str().filter(|w| !w.trim().is_empty()).map(String::from), args: v["args"].clone() })
}

/// The shortcuts in force: which keys do what, and lines of the file that can't be used, with the reason.
#[derive(Default)]
pub struct Shortcuts { pub on: Vec<(&'static str, Keys, bool)>, pub bad: Vec<String>, broken: bool, ids: Vec<String> }
impl Global for Shortcuts {}
impl Shortcuts { /// Whether the file says anything about a command.
    pub fn changed(&self, id: &str) -> bool { self.ids.iter().any(|i| i == id) } }
/// Other commands that would lose these keys to `id`.
pub fn clash(id: &str, k: &Keys, cx: &App) -> Vec<&'static str> {
    if k.is_empty() { return vec![]; }
    let cmds = commands();
    let ctx = |i: &str| cmds.iter().find(|c| c.id == i).and_then(|c| c.ctx);
    let mut v = vec![];
    for (i, on, _) in &cx.global::<Shortcuts>().on { if *i != id && (on.starts_with(k) || k.starts_with(on)) && meet(ctx(i), ctx(id)) && let Some(c) = cmds.iter().find(|c| c.id == *i) && !v.contains(&c.title) { v.push(c.title); } }
    v
}

fn load() -> (Vec<Rule>, Vec<String>, bool) {
    let p = path();
    let (mut rules, mut bad) = (vec![], vec![]);
    let v = config::read_jsonc(&p);
    let broken = v.as_ref().is_none_or(|v| !v.is_array()) && std::fs::read_to_string(&p).is_ok_and(|s| spans(&s).is_none_or(|v| !v.is_empty()));
    for x in v.iter().flat_map(|v| v.as_array().into_iter().flatten()) { match rule(x) { Ok(r) => rules.push(r), Err(e) => bad.push(e) } }
    (rules, bad, broken)
}
fn meet(a: Option<&str>, b: Option<&str>) -> bool {
    let term = |c: Option<&str>| c.is_some_and(|c| c.starts_with("Terminal"));
    let not = |c: Option<&str>| c.is_some_and(|c| c.starts_with("Editor") || c.contains("!Terminal"));
    !(term(a) && not(b) || term(b) && not(a))
}
type Bound = (&'static str, Keys, Option<String>, Box<dyn Action>, bool);
/// Built-in keys with the rules applied in order.
fn mix(rules: &[Rule], cmds: &[Cmd], built: &[KeyBinding], bad: &mut Vec<String>) -> Vec<Bound> {
    let ctx_of = |a: &dyn Action, k: &KeyBinding| -> (Option<&'static str>, Option<String>) { let c = cmds.iter().find(|c| c.act.partial_eq(a)); (c.map(|c| c.id), k.predicate().map(|p| p.to_string())) };
    let mut v: Vec<Bound> = built.iter().filter_map(|k| { let (id, ctx) = ctx_of(k.action(), k); Some((id?, keys_of(k), ctx, k.action().boxed_clone(), false)) }).collect();
    for r in rules {
        if r.off { v.retain(|b| !(b.0 == r.id && (r.keys.is_empty() || b.1 == r.keys))); continue; }
        // An empty command only frees the key.
        let start = |b: &Keys| b.starts_with(&r.keys) || r.keys.starts_with(b);
        if r.id.is_empty() { v.retain(|b| !start(&b.1)); continue; }
        let Some(c) = cmds.iter().find(|c| c.id == r.id) else { bad.push(format!("{}: there is no {} here", show(&r.keys), r.id)); continue };
        let act: Box<dyn Action> = match (&r.args, r.id.as_str()) { (Value::String(s), "workbench.action.tasks.runTask") => Box::new(RunTask(Some(s.clone().into()))), _ => c.act.boxed_clone() };
        let ctxs: Vec<Option<String>> = match &r.when {
            None => {
                // The newest wins wherever both would work, and a chord can't start with a shortcut.
                v.retain(|b| !(start(&b.1) && meet(b.2.as_deref(), c.ctx)));
                vec![c.ctx.map(String::from)]
            }
            Some(w) => match when(w) { Some(w) => w.into_iter().map(|w| Some(match c.ctx { _ if w.is_empty() => return c.ctx.map(String::from), Some(x) if !w.contains(x) => format!("{x} && {w}"), _ => w })).collect(), None => { bad.push(format!("{}: “{w}” can't be told here", show(&r.keys))); continue } },
        };
        for x in ctxs { v.push((c.id, r.keys.clone(), x, act.boxed_clone(), true)); }
    }
    v
}

/// Binds every key afresh from the built-in ones and the file.
pub fn apply(cx: &mut App) {
    let cmds = commands();
    let (rules, mut bad, broken) = load();
    let built: Vec<KeyBinding> = workspace_keys().into_iter().chain(editor::keys()).chain(crate::terminal::keys()).chain(crate::app_keys()).collect();
    let built = if MAC { built } else { for_pc(built, cx) };
    let v = mix(&rules, &cmds, &built, &mut bad);
    cx.clear_key_bindings();
    let mut on = vec![];
    let mut out = vec![];
    for (id, ks, ctx, act, mine) in v {
        let t = ks.iter().map(Press::gpui).collect::<Vec<_>>().join(" ");
        let p = match ctx.as_deref().map(KeyBindingContextPredicate::parse) { None => None, Some(Ok(p)) => Some(Rc::new(p)), Some(Err(e)) => { bad.push(format!("{}: {e}", show(&ks))); continue } };
        match KeyBinding::load(&t, act, p, false, None, cx) { Ok(b) => { out.push(b.with_meta(KeyBindingMetaIndex(mine as u32))); on.push((id, ks, mine)); } Err(e) => bad.push(format!("{}: {e}", show(&ks))) }
    }
    cx.bind_keys(out);
    if broken { bad.insert(0, "keybindings.json has a mistake in it, so none of it is used".into()); }
    for b in &bad { crate::output::say("Kalpa Code", &format!("Keyboard shortcuts: {b}")); }
    let ids = rules.into_iter().map(|r| r.id).collect();
    cx.set_global(Shortcuts { on, bad, broken, ids });
    // Menus show the shortcuts too.
    cx.set_menus(crate::menus());
}
fn workspace_keys() -> Vec<KeyBinding> { crate::workspace::keys() }

/// The shortcut to show beside a command: the person's own if there is one.
pub fn shown(a: &dyn Action, cx: &App) -> String {
    let map = cx.key_bindings();
    let map = map.borrow();
    let all: Vec<&KeyBinding> = map.bindings_for_action(a).collect();
    all.iter().rev().find(|b| b.meta() == Some(KeyBindingMetaIndex(1))).or(all.first()).map_or(String::new(), |b| show(&keys_of(b)))
}

/// Where each entry of a JSON list is in its text. Comments and strings are stepped over. Nothing if it isn't a list.
fn spans(t: &str) -> Option<Vec<Range<usize>>> {
    let b = t.as_bytes();
    let (mut i, mut depth, mut start, mut out, mut opened) = (0, 0, None, vec![], false);
    let mut last = 0;
    while i < b.len() {
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'/') => { while i < b.len() && b[i] != b'\n' { i += 1; } continue; }
            b'/' if b.get(i + 1) == Some(&b'*') => { i = t[i + 2..].find("*/").map_or(b.len(), |n| i + n + 4); continue; }
            c if c.is_ascii_whitespace() => { i += 1; continue; }
            0xEF | 0xBB | 0xBF if !opened => { i += 1; continue; }
            _ if !opened => { if b[i] != b'[' { return None; } (opened, depth) = (true, 1); }
            b',' if depth == 1 => if let Some(s) = start.take() { out.push(s..last); },
            c => {
                if depth == 0 { return None; }
                if c == b']' && depth == 1 { if let Some(s) = start.take() { out.push(s..last); } depth = 0; i += 1; continue; }
                if start.is_none() { start = Some(i); }
                match c { b'{' | b'[' => depth += 1, b'}' | b']' => depth -= 1, b'"' => { i += 1; while i < b.len() && b[i] != b'"' { i += if b[i] == b'\\' { 2 } else { 1 }; } } _ => {} }
                last = (i + 1).min(b.len());
            }
        }
        i += 1;
    }
    (!opened && t.trim().is_empty() || opened && depth == 0).then_some(out)
}
/// The file with the entries `drop` picks taken out and `add` put at the end. Comments stay where they are.
fn rewrite(t: &str, drop: impl Fn(&Value) -> bool, add: &[Value]) -> Option<String> {
    let mut t = if spans(t)?.is_empty() && !t.contains('[') { format!("{}[\n]\n", if t.trim().is_empty() { String::new() } else { format!("{}\n", t.trim_end()) }) } else { t.to_string() };
    for r in spans(&t)?.into_iter().rev() {
        let one: Value = serde_json::from_slice(&irosashi::jsonc_to_json(t[r.clone()].as_bytes())).ok()?;
        if !drop(&one) { continue; }
        let rest = &t[r.end..];
        let gap = rest.len() - rest.trim_start().len();
        // With its comma, and the line it stood on.
        let end = if rest[gap..].starts_with(',') { r.end + gap + 1 } else { r.end };
        let from = t[..r.start].rfind('\n').filter(|n| t[*n..r.start].trim().is_empty()).unwrap_or(r.start);
        t.replace_range(from..end, "");
    }
    if add.is_empty() { return Some(t); }
    let text = add.iter().map(|v| format!("\n  {{ {} }}", v.as_object().into_iter().flatten().map(|(k, x)| format!("{}: {x}", Value::from(k.as_str()))).collect::<Vec<_>>().join(", "))).collect::<Vec<_>>().join(",");
    match spans(&t)?.last() {
        Some(r) => { let rest = &t[r.end..]; let gap = rest.len() - rest.trim_start().len(); if rest[gap..].starts_with(',') { t.insert_str(r.end + gap + 1, &text) } else { t.insert_str(r.end, &format!(",{text}")) } }
        None => { let at = open_at(&t)?; t.insert_str(at, &if t[at..].starts_with('\n') { text } else { text + "\n" }) }
    }
    Some(t)
}
/// Just past the list's opening bracket.
fn open_at(t: &str) -> Option<usize> {
    let mut i = 0;
    loop {
        let r = &t[i..];
        let s = r.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
        i += r.len() - s.len();
        if s.starts_with("//") { i += s.find('\n')?; } else if s.starts_with("/*") { i += s.find("*/")? + 2; } else { return s.starts_with('[').then_some(i + 1); }
    }
}

/// Changes a command's shortcut: `old` goes, whether built in or the person's own, and `new` comes. Without `old`, `new` is one more.
pub fn change(id: &str, old: Option<(&Keys, bool)>, new: Option<&Keys>, cx: &mut App) -> Result<(), String> {
    let mut add = vec![];
    if let Some((k, false)) = old { add.push(serde_json::json!({"key": code(k), "command": format!("-{id}")})); }
    if let Some(k) = new { add.push(serde_json::json!({"key": code(k), "command": id})); }
    edit(|v| rule(v).is_ok_and(|r| r.id == id && (!r.off && old.is_some_and(|o| o.1 && *o.0 == r.keys) || r.off && Some(&r.keys) == new)), &add, cx)
}
/// Takes away everything the file says about a command.
pub fn reset(id: &str, cx: &mut App) -> Result<(), String> { edit(|v| rule(v).is_ok_and(|r| r.id == id), &[], cx) }
fn edit(drop: impl Fn(&Value) -> bool, add: &[Value], cx: &mut App) -> Result<(), String> {
    let p = path();
    let t = match std::fs::read_to_string(&p) { Ok(t) => t, Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(), Err(e) => return Err(e.to_string()) };
    let bad = || "keybindings.json has a mistake in it. Correct that first.".to_string();
    if cx.global::<Shortcuts>().broken { return Err(bad()); }
    let t = rewrite(&t, drop, add).ok_or_else(bad)?;
    config::write_atomic(&p, t.as_bytes()).map_err(|e| e.to_string())?;
    apply(cx);
    Ok(())
}
/// Makes the file if there is none, and says where it is.
pub fn file() -> PathBuf {
    let p = path();
    if !p.exists() { let _ = config::write_atomic(&p, b"// Your own keyboard shortcuts, written as in VS Code.\n// A command with a minus before it takes a built-in shortcut away.\n[\n]\n"); }
    p
}

#[cfg(test)]
mod tests {
    use super::{commands, load, mix, read_keys, rewrite, rule, show, when};
    use gpui::KeyBinding;
    use serde_json::json;
    #[test]
    fn shortcuts_of_a_pc() {
        let pc = |t: &str, editing, terminal| super::Press::read(t).unwrap().on_a_pc(editing, terminal).map_or("none".into(), |p| p.full().words());
        for (t, w) in [("shift+cmd+p", "Ctrl+Shift+P"), ("cmd+up", "Ctrl+Home"), ("cmd+left", "none"), ("alt+left", "Ctrl+Left"), ("shift+alt+up", "Shift+Alt+Up"), ("alt+cmd+up", "Ctrl+Alt+Up"), ("ctrl+f", "none"), ("ctrl+space", "Ctrl+Space"), ("cmd+z", "Ctrl+Z"), ("f12", "F12")] { assert_eq!(pc(t, true, false), w, "{t}"); }
        assert_eq!((pc("cmd+c", false, true), pc("ctrl+`", false, false)), ("Ctrl+Shift+C".into(), "Ctrl+`".into()));
        assert_eq!(super::spelled("Claude Code (⌥⌘B), ⇧⌘Esc"), "Claude Code (Ctrl+Alt+B), Ctrl+Shift+Esc");
    }
    #[test]
    fn keys_read_and_show() {
        for (t, s) in [("shift+cmd+p", "⇧⌘P"), ("cmd+k cmd+s", "⌘K ⌘S"), ("ctrl+shift+`", "⌃⇧`"), ("cmd++", "⇧⌘="), ("cmd+[BracketLeft]", "⌘["), ("alt+f12", "⌥F12"), ("ctrl+-", "⌃-"), ("cmd+[KeyP]", "⌘P")] { assert_eq!(show(&read_keys(t).expect(t)), s, "{t}"); }
        assert!(read_keys("cmd+oem_5").is_none() && read_keys("hyper+p").is_none() && read_keys("").is_none());
        assert_eq!(read_keys("shift+cmd+]").unwrap()[0].gpui(), "cmd-}");
    }
    #[test]
    fn whens() {
        assert_eq!(when("editorTextFocus && !editorReadonly"), Some(vec!["Editor && full".into()]));
        assert_eq!(when("foo || terminalFocus"), Some(vec!["Terminal".into()]));
        assert_eq!(when("suggestWidgetVisible"), None);
    }
    #[test]
    fn names_are_one_of_a_kind() {
        let v = commands();
        for (i, c) in v.iter().enumerate() { assert!(!v[..i].iter().any(|d| d.id == c.id || d.act.partial_eq(&*c.act)), "{}", c.id); }
    }
    #[test]
    fn every_built_in_key_has_a_name() {
        let v = commands();
        for k in crate::workspace::keys().iter().chain(&crate::editor::keys()).chain(&crate::terminal::keys()).chain(&crate::app_keys()) { assert!(v.iter().any(|c| c.act.partial_eq(k.action())), "{}", k.action().name()); }
    }
    #[test]
    fn rules_go_over_the_built_in_ones() {
        let cmds = commands();
        let built: Vec<KeyBinding> = crate::workspace::keys().into_iter().chain(crate::editor::keys()).chain(crate::terminal::keys()).collect();
        let mut bad = vec![];
        let rules: Vec<_> = [json!({"key": "cmd+d", "command": "workbench.action.files.save"}), json!({"key": "cmd+s", "command": "-workbench.action.files.save"}), json!({"key": "cmd+c", "command": "editor.action.deleteLines"}), json!({"key": "cmd+k", "command": "undo"}), json!({"key": "f7", "command": "no.such"}), json!({"key": "cmd+u", "command": "undo", "when": "odd"})].iter().map(|v| rule(v).unwrap()).collect();
        let v = mix(&rules, &cmds, &built, &mut bad);
        let ids = |k: &str| { let k = read_keys(k).unwrap(); v.iter().filter(|b| b.1 == k).map(|b| b.0).collect::<Vec<_>>() };
        assert_eq!(ids("cmd+d"), ["workbench.action.files.save"]);
        assert!(ids("cmd+s").is_empty());
        // The terminal's own copy stays.
        assert_eq!(ids("cmd+c"), ["workbench.action.terminal.copySelection", "editor.action.deleteLines"]);
        // A key that chords began with ends them.
        assert_eq!(ids("cmd+k"), ["workbench.action.terminal.clear", "undo"]);
        assert!(ids("cmd+k cmd+t").is_empty() && bad.len() == 2);
        let _ = load;
    }
    #[test]
    fn the_file_keeps_its_comments() {
        let add = [json!({"key": "cmd+d", "command": "x"})];
        let line = "\n  { \"key\": \"cmd+d\", \"command\": \"x\" }";
        assert_eq!(rewrite("", |_| false, &add).unwrap(), format!("[{line}\n]\n"));
        assert_eq!(rewrite("// a [\n[]", |_| false, &add).unwrap(), format!("// a [\n[{line}\n]"));
        let t = "// mine\n[\n  // one\n  { \"key\": \"a\", \"command\": \"b\" }, // two\n  { \"key\": \"]\", \"command\": \"c\" },\n]\n";
        assert_eq!(rewrite(t, |v| v["command"] == "b", &add).unwrap(), format!("// mine\n[\n  // one // two\n  {{ \"key\": \"]\", \"command\": \"c\" }},{line}\n]\n"));
        assert!(rewrite("{}", |_| false, &add).is_none() && rewrite("[{", |_| false, &add).is_none());
    }
}
