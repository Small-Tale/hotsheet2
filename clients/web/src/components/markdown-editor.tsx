import './markdown-editor.css';

import { lengthVar, px } from '@kerfjs/ui/css-values';
import { EditorFrame } from '@kerfjs/ui/editor-frame';
import { LucideIcon } from '@kerfjs/ui/lucide-icon';
import { Toolbar } from '@kerfjs/ui/toolbar';
import { ToolbarControlGroup } from '@kerfjs/ui/toolbar-control-group';
import { ToolbarText } from '@kerfjs/ui/toolbar-text';
import type { SafeHtml } from 'kerfjs';
import { Maximize2, Minimize2 } from 'lucide';

import type { AttachmentReferenceContext } from '../attachment-references';
import { MarkdownPreview } from './markdown-preview';

export type MarkdownEditorMode = 'write' | 'preview';
export interface MarkdownEditorSourceSizing {
  height?: number;
  finePointerResize: boolean;
}
export interface MarkdownEditorProps {
  value: string;
  mode: MarkdownEditorMode;
  expanded?: boolean;
  dirty?: boolean;
  label?: string;
  appearance?: 'standalone' | 'embedded';
  /**
   * `flush` drops the preview and source padding so a host surface that owns its own inset (the
   * inspector Details surface, HS2-MGVE50) aligns the text to its column.
   */
  inset?: 'padded' | 'flush';
  showExpand?: boolean;
  expandAction?: string;
  editable?: boolean;
  sourceSizing?: MarkdownEditorSourceSizing;
  attachmentContext?: AttachmentReferenceContext;
  /**
   * Replaces the rendered Markdown inside the preview surface while keeping its click-to-edit entry.
   * The sidebar's FEEDBACK NEEDED description shows its CHOICE groups as selectable lists here
   * (HS2-0MET3B). The slot holds its own controls, so the surface is a labelled group, not a button;
   * a click or Enter on the prose still begins editing and a control keeps its own action.
   */
  preview?: SafeHtml;
}

export function MarkdownEditor({
  value,
  mode,
  expanded = false,
  label = 'Markdown content',
  appearance = 'standalone',
  inset = 'padded',
  showExpand = true,
  expandAction = 'toggle-markdown-expanded',
  editable = true,
  sourceSizing,
  attachmentContext,
  preview,
}: MarkdownEditorProps) {
  const empty = !value.trim(),
    embedded = appearance === 'embedded';
  return (
    <section
      class={`${expanded ? 'markdown-editor markdown-editor--expanded' : 'markdown-editor'}${appearance === 'embedded' ? ' markdown-editor--embedded' : ''}${inset === 'flush' ? ' markdown-editor--flush' : ''}`}
      data-component="markdown-editor"
      data-mode={mode}
      data-expanded={String(expanded)}
      data-appearance={appearance}
      data-inset={inset}
    >
      <EditorFrame
        mode={mode === 'write' ? 'source' : 'preview'}
        appearance={embedded ? 'embedded' : 'framed'}
        inset={inset === 'flush' ? 'none' : 'comfortable'}
        expanded={expanded}
        label={label}
        sourceAutosize={embedded}
        sourceHeight={embedded && sourceSizing?.height !== undefined ? px(sourceSizing.height) : undefined}
        sourceResize={embedded && (sourceSizing?.finePointerResize ?? true) ? 'fine-pointer' : undefined}
        sourceFont="monospace"
        sourceFontSize={lengthVar('--markdown-editor-source-font-size')}
        toolbar={
          !embedded || showExpand ? (
            <Toolbar
              label={`${label} Toolbar`}
              dividerSides={embedded ? '' : 'b'}
              leading={
                embedded ? undefined : (
                  <ToolbarText size="small" text={mode === 'write' ? 'Editing Markdown' : 'Markdown'} />
                )
              }
              trailing={
                showExpand ? (
                  <ToolbarControlGroup single appearance="borderless">
                    <button
                      type="button"
                      data-action={expandAction}
                      aria-label={expanded ? 'Use inline editor' : 'Expand editor'}
                      title={expanded ? 'Use inline editor' : 'Expand editor'}
                    >
                      <LucideIcon
                        size={15.2}
                        icon={expanded ? Minimize2 : Maximize2}
                        name={expanded ? 'minimize-2' : 'maximize-2'}
                      />
                    </button>
                  </ToolbarControlGroup>
                ) : undefined
              }
            />
          ) : undefined
        }
      >
        {mode === 'write' ? (
          <textarea name="markdown-source" aria-label={label} spellcheck="true">
            {value}
          </textarea>
        ) : (
          <div
            class="markdown-editor__preview"
            role={editable ? (preview === undefined ? 'button' : 'group') : undefined}
            tabIndex={editable ? 0 : undefined}
            data-action={editable ? 'edit-markdown' : undefined}
            data-empty={String(empty)}
            aria-label={editable ? `Edit ${label}` : label}
            title={editable ? (empty ? 'Click to add Markdown' : 'Click to edit') : undefined}
          >
            {preview ?? (
              <MarkdownPreview
                source={value}
                emptyLabel={editable ? 'Click to add Markdown.' : 'No details.'}
                attachmentContext={attachmentContext}
              />
            )}
          </div>
        )}
      </EditorFrame>
    </section>
  );
}
