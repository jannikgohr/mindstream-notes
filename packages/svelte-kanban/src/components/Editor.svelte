<script lang="ts">
  import { getContext, setContext, type ComponentProps, untrack } from 'svelte';
  import {
    Editor as EditorBase,
    registerEditorItem
  } from '@svar-ui/svelte-editor';
  import {
    DatePicker,
    MultiCombo,
    RichSelect,
    Slider
  } from '@svar-ui/svelte-core';
  import { locale, type ILocale } from '@svar-ui/lib-dom';
  import { en } from '@svar-ui/kanban-locales';
  import { en as coreEn } from '@svar-ui/core-locales';
  import { isSame } from '@svar-ui/lib-state';
  import { getEditorItems } from '../defaults.js';
  import './editor.css';

  registerEditorItem('richselect', RichSelect);
  registerEditorItem('multicombo', MultiCombo);
  registerEditorItem('datepicker', DatePicker);
  registerEditorItem('slider', Slider);

  type BaseEditorProps = ComponentProps<typeof EditorBase>;
  type EditorProps = Omit<BaseEditorProps, 'values'> & {
    api: any;
    values?: never;
    mobile?: boolean;
    onOpenChange?: (open: boolean) => void;
  };
  type EditorChangeEvent = Parameters<
    NonNullable<BaseEditorProps['onchange']>
  >[0];
  type EditorSaveEvent = Parameters<NonNullable<BaseEditorProps['onsave']>>[0];
  type EditorActionEvent = Parameters<
    NonNullable<BaseEditorProps['onaction']>
  >[0];

  let {
    api,
    values: _values,
    items = getEditorItems(),
    placement = 'sidebar',
    layout = 'default',
    focus = true,
    css = '',
    topBar,
    autoSave = true,
    onchange,
    onsave,
    onaction,
    mobile = false,
    onOpenChange,
    ...editorProps
  }: EditorProps = $props();
  const { editorData, cards } = untrack(() => api.getReactiveState());

  let l = getContext<ILocale | undefined>('wx-i18n');
  if (!l) {
    l = locale({ ...en, ...coreEn });
    setContext('wx-i18n', l);
  }
  const _ = l.getGroup('kanban');

  function translate(value: any) {
    return typeof value === 'string' ? _(value) : value;
  }

  function applyLocale(list: any[]): any[] {
    return list.map((item) => {
      const next = { ...item };
      next.label = translate(next.label);
      if (Array.isArray(next.options)) {
        next.options = next.options.map((opt: any) => ({
          ...opt,
          label: translate(opt.label)
        }));
      }
      return next;
    });
  }

  const cItems = $derived(applyLocale(items));

  const defaultTopBar = $derived({
    items: [
      mobile
        ? {
            comp: 'button',
            icon: 'wxi-close',
            id: 'close',
            title: 'Close'
          }
        : { comp: 'icon', icon: 'wxi-close', id: 'close' },
      { comp: 'spacer' },
      ...(mobile
        ? [
            {
              comp: 'button',
              id: 'duplicate',
              text: _('Duplicate card'),
              onclick: handleDuplicate
            }
          ]
        : []),
      {
        comp: 'button',
        id: 'delete',
        text: _('Delete'),
        type: 'primary danger',
        onclick: handleDelete
      }
    ]
  });
  const editorTopBar = $derived(topBar === undefined ? defaultTopBar : topBar);
  const editorCss = $derived(
    ['wx-editor-kanban', mobile ? 'wx-editor-kanban-mobile' : '', css]
      .filter(Boolean)
      .join(' ')
  );

  $effect(() => {
    onOpenChange?.(Boolean($editorData));
  });

  let values = $state.raw<Record<string, any> | null>(null);
  /** The field being typed in, and its text. It follows the card again once
   *  the text is committed or the field loses the focus. */
  let typing = $state.raw<{ key: string; value: any } | null>(null);

  // `editorData` is the card as it was when the editor opened. Take over what
  // has changed on the card since, as a new object only when something has:
  // the form starts over from every one it gets.
  $effect.pre(() => {
    const opened = $editorData;
    const live = opened && $cards.getById(opened.id);
    const editors = cItems;
    const typed = typing;
    untrack(() => {
      if (!opened) values = null;
      if (values?.id !== opened?.id) typing = null;
      if (!live) return;
      const kept = values?.id === live.id ? typed : null;
      const behind = editors.some(
        ({ key }) => key !== kept?.key && !isSame(live[key], values?.[key])
      );
      if (values?.id === live.id && !behind) return;
      values = kept ? { ...live, [kept.key]: kept.value } : { ...live };
    });
  });

  function handleSave(ev: EditorSaveEvent) {
    onsave?.(ev);
    const data = $editorData;
    if (!data) return;
    const changed: Record<string, any> = {};
    for (const key of Object.values(ev.changes)) changed[key] = ev.values[key];
    api.exec('update-card', { id: data.id, card: changed });
  }

  function handleChange(ev: EditorChangeEvent) {
    typing = ev.input ? { key: ev.key, value: ev.value } : null;
    onchange?.(ev);
  }

  function handleDelete() {
    const data = $editorData;
    if (!data) return;
    api.exec('delete-card', { id: data.id });
    api.exec('select-card', { id: null });
  }

  function handleDuplicate() {
    const data = $editorData;
    if (!data) return;
    api.exec('duplicate-card', { id: data.id });
  }

  function handleAction(ev: EditorActionEvent) {
    onaction?.(ev);
    const { item } = ev;
    if (item.id === 'close' && !!item.comp) {
      api.exec('select-card', { id: null });
    }
  }
</script>

<svelte:document onfocusout={() => (typing = null)} />

{#if values}
  <EditorBase
    {...editorProps}
    {focus}
    items={cItems}
    topBar={editorTopBar}
    {autoSave}
    onchange={handleChange}
    onaction={handleAction}
    onsave={handleSave}
    {placement}
    {layout}
    {values}
    css={editorCss}
  />
{/if}
