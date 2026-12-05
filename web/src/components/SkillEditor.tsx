import React, { useEffect, useRef } from 'react';
import { EditorState, Compartment } from '@codemirror/state';
import { EditorView, keymap, lineNumbers, highlightActiveLine } from '@codemirror/view';
import { defaultKeymap, history, historyKeymap } from '@codemirror/commands';
import { HighlightStyle, syntaxHighlighting } from '@codemirror/language';
import { markdown } from '@codemirror/lang-markdown';
import { yamlFrontmatter, yaml } from '@codemirror/lang-yaml';
import { json } from '@codemirror/lang-json';
import { python } from '@codemirror/lang-python';
import { javascript } from '@codemirror/lang-javascript';
import { tags } from '@lezer/highlight';

const workbenchTheme = EditorView.theme({
  '&': {
    backgroundColor: 'var(--bg-surface)',
    color: 'var(--text-primary)',
    fontFamily: 'var(--font-mono)',
    fontSize: '13px',
    lineHeight: '20px',
    height: '100%',
  },
  '.cm-scroller': {
    overflow: 'auto',
    fontFamily: 'var(--font-mono)',
  },
  '.cm-content': {
    padding: '12px 0',
    caretColor: 'var(--text-primary)',
  },
  '.cm-gutters': {
    backgroundColor: 'var(--bg-surface)',
    color: 'var(--text-muted)',
    borderRight: '1px solid var(--border-hairline)',
    minWidth: '40px',
  },
  '.cm-activeLine': {
    backgroundColor: 'var(--bg-subtle)',
  },
  '.cm-activeLineGutter': {
    backgroundColor: 'var(--bg-subtle)',
    color: 'var(--text-primary)',
  },
  '&.cm-focused': {
    outline: 'none',
  },
});

const workbenchHighlight = syntaxHighlighting(
  HighlightStyle.define([
    { tag: tags.heading, color: 'var(--text-primary)', fontWeight: '600' },
    { tag: [tags.propertyName, tags.attributeName], color: 'var(--status-warn)' },
    { tag: [tags.string, tags.special(tags.string)], color: 'var(--status-synced)' },
    { tag: [tags.keyword, tags.operator], color: 'var(--text-primary)', fontWeight: '500' },
    { tag: tags.comment, color: 'var(--text-muted)' },
    { tag: [tags.number, tags.bool], color: 'var(--status-modified)' },
  ]),
);

function languageForPath(relPath: string) {
  const lower = relPath.toLowerCase();
  if (lower === 'skill.md') {
    return yamlFrontmatter({ content: markdown() });
  }
  if (lower.endsWith('.md')) {
    return markdown();
  }
  if (lower.endsWith('.yaml') || lower.endsWith('.yml')) {
    return yaml();
  }
  if (lower.endsWith('.json')) {
    return json();
  }
  if (lower.endsWith('.py')) {
    return python();
  }
  if (lower.endsWith('.js') || lower.endsWith('.mjs') || lower.endsWith('.ts')) {
    return javascript({ typescript: lower.endsWith('.ts') });
  }
  return [];
}

export const SkillEditor: React.FC<{
  relPath: string;
  value: string;
  readOnly?: boolean;
  onChange?: (next: string) => void;
  onSave?: () => void;
}> = ({ relPath, value, readOnly = false, onChange, onSave }) => {
  const hostRef = useRef<HTMLDivElement | null>(null);
  const viewRef = useRef<EditorView | null>(null);
  const langCompartment = useRef(new Compartment());
  const onChangeRef = useRef(onChange);
  const onSaveRef = useRef(onSave);
  onChangeRef.current = onChange;
  onSaveRef.current = onSave;

  useEffect(() => {
    const host = hostRef.current;
    if (!host) return;

    const state = EditorState.create({
      doc: value,
      extensions: [
        lineNumbers(),
        highlightActiveLine(),
        history(),
        keymap.of([
          ...defaultKeymap,
          ...historyKeymap,
          {
            key: 'Mod-s',
            run: () => {
              onSaveRef.current?.();
              return true;
            },
          },
        ]),
        langCompartment.current.of(languageForPath(relPath)),
        workbenchTheme,
        workbenchHighlight,
        EditorState.readOnly.of(readOnly),
        EditorView.lineWrapping,
        EditorView.updateListener.of((u) => {
          if (u.docChanged) {
            onChangeRef.current?.(u.state.doc.toString());
          }
        }),
      ],
    });

    const view = new EditorView({ state, parent: host });
    viewRef.current = view;

    return () => {
      view.destroy();
      viewRef.current = null;
    };
  }, [relPath, readOnly]);

  useEffect(() => {
    const view = viewRef.current;
    if (!view) return;
    const current = view.state.doc.toString();
    if (current !== value) {
      view.dispatch({
        changes: { from: 0, to: current.length, insert: value },
      });
    }
  }, [value]);

  return (
    <div
      ref={hostRef}
      className="h-full w-full overflow-hidden rounded-[8px] border border-[var(--border-hairline)] bg-[var(--bg-surface)]"
    />
  );
};
