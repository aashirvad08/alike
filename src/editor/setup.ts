import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import {
  bracketMatching,
  foldGutter,
  foldKeymap,
  indentOnInput,
  LanguageDescription,
  syntaxHighlighting,
} from "@codemirror/language";
import { languages } from "@codemirror/language-data";
import { highlightSelectionMatches, search, searchKeymap } from "@codemirror/search";
import { Compartment, EditorState, type Extension, Text, type TransactionSpec } from "@codemirror/state";
import {
  crosshairCursor,
  drawSelection,
  dropCursor,
  highlightActiveLine,
  highlightActiveLineGutter,
  highlightSpecialChars,
  keymap,
  lineNumbers,
  rectangularSelection,
} from "@codemirror/view";

import { basename } from "../lib/paths";
import { editorTheme, highlightStyle } from "./theme";

/** Files larger than this open without syntax highlighting, to stay responsive. */
export const MAX_HIGHLIGHT_CHARS = 2 * 1024 * 1024;

const language = new Compartment();
/** The line separator: CRLF for a Windows file, else CodeMirror's default. */
const separator = new Compartment();
/** Read-only for a while, whatever the tab is otherwise. */
const frozen = new Compartment();

// Deliberately no autocompletion, linting or language intelligence: syntax
// highlighting only (Phase 2). Search is CodeMirror's panel: Cmd+F, Cmd+G, Cmd+Alt+F.
const extensions: Extension = [
  lineNumbers(),
  highlightActiveLineGutter(),
  highlightSpecialChars(),
  history(),
  foldGutter(),
  drawSelection(),
  dropCursor(),
  EditorState.allowMultipleSelections.of(true),
  indentOnInput(),
  syntaxHighlighting(highlightStyle),
  bracketMatching(),
  rectangularSelection(),
  crosshairCursor(),
  highlightActiveLine(),
  highlightSelectionMatches(),
  search({ top: true }),
  keymap.of([...defaultKeymap, ...searchKeymap, ...historyKeymap, ...foldKeymap, indentWithTab]),
  editorTheme,
];

/**
 * The editor state for a file's text (read-only for text that is not a workspace
 * file, such as an agent's). Each tab owns one, so undo history,
 * selection and folds survive switching tabs. Windows line endings are kept: a
 * file whose first line break is CRLF is edited and saved with CRLF.
 */
export function createEditorState(text: string, { readOnly = false, frozen: isFrozen = false } = {}): EditorState {
  return EditorState.create({
    doc: text,
    extensions: [
      frozen.of(isFrozen ? EditorState.readOnly.of(true) : []),
      extensions,
      language.of([]),
      separator.of(separatorFor(text)),
      readOnly ? EditorState.readOnly.of(true) : [],
    ],
  });
}

/**
 * Replaces the whole text with `text`, taking its line endings too, so a file
 * whose line endings changed on disk is saved with the new ones.
 */
export function replaceText(state: EditorState, text: string): TransactionSpec {
  const crlf = usesCrlf(text);
  return {
    // Split here, as the new state will: the old one would split by its own separator.
    changes: { from: 0, to: state.doc.length, insert: Text.of(text.split(crlf ? "\r\n" : /\r\n?|\n/)) },
    effects: separator.reconfigure(separatorFor(text)),
  };
}

/** Stops the state being edited, or lets it be again (as it was made). */
export function setFrozen(on: boolean) {
  return frozen.reconfigure(on ? EditorState.readOnly.of(true) : []);
}

function usesCrlf(text: string): boolean {
  const firstBreak = text.indexOf("\n");
  return firstBreak > 0 && text[firstBreak - 1] === "\r";
}

function separatorFor(text: string): Extension {
  return usesCrlf(text) ? EditorState.lineSeparator.of("\r\n") : [];
}

/** The document's full text, with its own line separator. */
export function textOf(state: EditorState): string {
  return state.sliceDoc();
}

/** Whether the state still needs a language loaded for `path`. */
export function needsLanguage(state: EditorState, path: string): boolean {
  return (
    state.doc.length <= MAX_HIGHLIGHT_CHARS &&
    isEmpty(language.get(state)) &&
    LanguageDescription.matchFilename(languages, basename(path)) !== null
  );
}

/**
 * Loads syntax highlighting for `path`, fetching the grammar on first use. Grammars
 * are separate chunks, so only the languages actually opened are ever loaded.
 */
export async function loadLanguage(path: string): Promise<Extension | null> {
  const description = LanguageDescription.matchFilename(languages, basename(path));
  if (!description) return null;
  return description.support ?? (await description.load());
}

export function setLanguage(support: Extension) {
  return language.reconfigure(support);
}

function isEmpty(extension: Extension | undefined): boolean {
  return extension === undefined || (Array.isArray(extension) && extension.length === 0);
}
