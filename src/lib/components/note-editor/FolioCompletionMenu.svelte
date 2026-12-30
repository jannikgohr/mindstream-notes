<script lang="ts">
  /**
   * The `[[` and `@` menus of a Folio note, drawn like the classic editor's
   * `WikilinkMenu` and `UserMentionMenu`. Folio keeps the query, the items
   * and the highlight; this only draws them. An item's `icon` is
   * `note:<kind>` for a note or `at-sign` for a person, see
   * `FolioNoteEditor`.
   */
  import { tick } from 'svelte';
  import { computePosition, flip, offset, shift, size } from '@floating-ui/dom';
  import { AtSign, Folder } from '@lucide/svelte';
  import type { CompletionActions, CompletionState } from 'folio-codemirror';
  import NoteKindIcon from '$lib/components/NoteKindIcon.svelte';
  import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
  import { shortName } from '$lib/utils';
  import { portalToBody } from './typeahead-popup.svelte';

  interface Props {
    menu: CompletionState;
    actions: CompletionActions;
    /** How many people `@` can offer, null while they are looked up. */
    people?: number | null;
  }
  let { menu, actions, people = null }: Props = $props();

  const wikilink = $derived(menu.kind === 'wikilink');
  let el = $state<HTMLDivElement | null>(null);
  let list = $state<HTMLDivElement | null>(null);
  let positioned = $state(false);
  let run = 0;

  $effect(() => {
    const anchor = menu.anchor;
    if (!el) return;
    const mine = ++run;
    const floating = el;
    void computePosition(
      {
        getBoundingClientRect: () => ({
          ...anchor,
          x: anchor.left,
          y: anchor.top,
          width: anchor.right - anchor.left,
          height: anchor.bottom - anchor.top
        })
      },
      floating,
      {
        strategy: 'fixed',
        placement: 'bottom-start',
        middleware: [
          offset(6),
          flip({ padding: 8 }),
          shift({ padding: 8 }),
          size({
            padding: 8,
            apply({ availableHeight, elements }) {
              elements.floating.style.maxHeight = `${Math.min(availableHeight, 360)}px`;
            }
          })
        ]
      }
    ).then(({ x, y }) => {
      if (mine !== run) return;
      floating.style.left = `${x}px`;
      floating.style.top = `${y}px`;
      positioned = true;
    });
  });

  $effect(() => {
    const index = menu.highlight;
    void tick().then(() =>
      (list?.children[index] as HTMLElement | undefined)?.scrollIntoView({
        block: 'nearest'
      })
    );
  });
</script>

<div
  use:portalToBody
  bind:this={el}
  class="fixed z-50 flex flex-col overflow-hidden rounded-xl border border-border bg-popover text-popover-foreground shadow-lg {positioned
    ? ''
    : 'invisible pointer-events-none'}"
  style:width={wikilink ? '280px' : '260px'}
  role="listbox"
  aria-label={tUi(
    wikilink ? 'editor.wikilink.menu.label' : 'editor.userMention.menu.label'
  )}
>
  {#if menu.items.length === 0}
    <p class="px-3 py-3 text-sm text-muted-foreground [overflow-wrap:anywhere]">
      {#if wikilink}
        {tUi('editor.wikilink.menu.empty')}
      {:else if people === null}
        {tUi('editor.userMention.menu.loading')}
      {:else if people > 0}
        {tUiFormat('editor.userMention.menu.noMatch', {
          query: shortName(menu.query.trim())
        })}
      {:else}
        {tUi('editor.userMention.menu.empty')}
      {/if}
    </p>
  {:else}
    <div
      bind:this={list}
      class="themed-scrollbar flex flex-col gap-0.5 overflow-y-auto p-2"
    >
      {#each menu.items as item, i (i)}
        {@const active = i === menu.highlight}
        <button
          type="button"
          role="option"
          aria-selected={active}
          class="flex w-full gap-3 rounded-md px-3 py-2 text-left text-sm transition-colors {wikilink
            ? 'items-start'
            : 'items-center'} {active
            ? 'bg-accent text-accent-foreground'
            : 'hover:bg-accent/60'}"
          onpointerdown={(event) => {
            // The editor keeps the focus, or Folio closes the menu.
            event.preventDefault();
            actions.pick(i);
          }}
          onmouseenter={() => actions.highlight(i)}
        >
          {#if item.icon?.startsWith('note:')}
            <NoteKindIcon
              kind={item.icon.slice('note:'.length)}
              class="mt-0.5 size-4 shrink-0 opacity-60"
            />
          {:else}
            <AtSign class="size-4 shrink-0 opacity-60" aria-hidden="true" />
          {/if}
          {#if wikilink}
            <span class="min-w-0 flex-1">
              <span class="block truncate font-medium">{item.label}</span>
              {#if item.detail}
                <span class="mt-0.5 flex items-center gap-1 text-xs opacity-70">
                  <Folder class="size-3 shrink-0" aria-hidden="true" />
                  <span class="truncate">{item.detail}</span>
                </span>
              {/if}
            </span>
          {:else}
            <span class="min-w-0 flex-1 truncate font-medium">{item.label}</span
            >
            {#if item.detail}
              <span class="shrink-0 text-xs opacity-70">{item.detail}</span>
            {/if}
          {/if}
        </button>
      {/each}
    </div>
  {/if}
</div>
