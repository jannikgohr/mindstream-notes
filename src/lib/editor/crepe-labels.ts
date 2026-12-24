import { Crepe, type CrepeConfig } from '@milkdown/crepe';
import { tUi } from '$lib/settings/i18n.svelte';

type FeatureConfigs = NonNullable<CrepeConfig['featureConfigs']>;

/** Crepe's own menus, bars and empty states in the app's language. Crepe
 *  reads them once, so an open editor keeps them until it is opened again. */
export function crepeLabels() {
  return {
    [Crepe.Feature.BlockEdit]: {
      textGroup: {
        label: tUi('editor.toolbar.text.group'),
        text: { label: tUi('editor.toolbar.text.normal') },
        h1: { label: tUi('editor.toolbar.text.h1') },
        h2: { label: tUi('editor.toolbar.text.h2') },
        h3: { label: tUi('editor.toolbar.text.h3') },
        h4: { label: tUi('editor.toolbar.text.h4') },
        h5: { label: tUi('editor.toolbar.text.h5') },
        h6: { label: tUi('editor.toolbar.text.h6') },
        quote: { label: tUi('editor.menu.quote') },
        divider: { label: tUi('editor.menu.divider') }
      },
      listGroup: {
        label: tUi('editor.toolbar.list.group'),
        bulletList: { label: tUi('editor.toolbar.list.bullet') },
        orderedList: { label: tUi('editor.toolbar.list.ordered') },
        taskList: { label: tUi('editor.toolbar.list.task') }
      },
      advancedGroup: {
        label: tUi('editor.toolbar.advanced.group'),
        image: { label: tUi('editor.toolbar.advanced.image') },
        codeBlock: { label: tUi('editor.toolbar.advanced.code') },
        table: { label: tUi('editor.toolbar.advanced.table') },
        math: { label: tUi('editor.toolbar.advanced.math') }
      }
    },
    [Crepe.Feature.Toolbar]: {
      boldLabel: tUi('editor.toolbar.bold'),
      italicLabel: tUi('editor.toolbar.italic'),
      strikethroughLabel: tUi('editor.selection.strikethrough'),
      codeLabel: tUi('editor.selection.code'),
      latexLabel: tUi('editor.selection.math'),
      linkLabel: tUi('editor.selection.link')
    },
    [Crepe.Feature.LinkTooltip]: {
      inputPlaceholder: tUi('editor.link.placeholder')
    },
    [Crepe.Feature.ImageBlock]: {
      inlineUploadButton: tUi('editor.image.uploadInline'),
      inlineUploadPlaceholderText: tUi('editor.image.orLink'),
      blockUploadButton: tUi('editor.image.upload'),
      blockUploadPlaceholderText: tUi('editor.image.orLink'),
      blockConfirmButton: tUi('editor.image.confirm'),
      blockCaptionPlaceholderText: tUi('editor.image.caption')
    },
    [Crepe.Feature.CodeMirror]: {
      searchPlaceholder: tUi('editor.code.searchLanguage'),
      noResultText: tUi('editor.code.noLanguage'),
      copyText: tUi('editor.code.copy'),
      previewToggleText: (previewOnly: boolean) =>
        tUi(previewOnly ? 'editor.code.editPreview' : 'editor.code.hideSource'),
      previewLabel: tUi('editor.code.preview'),
      previewLoading: tUi('editor.code.previewLoading')
    }
  } satisfies FeatureConfigs;
}
