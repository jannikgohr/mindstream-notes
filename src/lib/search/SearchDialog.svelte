<script lang="ts">
  /**
   * Joplin-style global note search.
   *
   * Mounted once at the root layout; opens via `openSearch()` (top-bar
   * button, hotkey, mobile top-bar). Type → debounced fetch from the Rust
   * `search_notes` command → results list with title + snippet matches
   * highlighted. Arrow keys move the selection, Enter opens, Esc closes.
   *
   * The dialog fires `requestOpenNote(id)` rather than calling any
   * shell-specific open routine — both DesktopLayout and MobileLayout
   * subscribe to that bus, so a single dialog drives both. On mobile the
   * dialog goes edge-to-edge; on desktop it sits centred at the top.
   */
  import { flushSync, onDestroy, tick, untrack } from 'svelte';
  import { Dialog } from 'bits-ui';
  import {
    Folder,
    RotateCcw,
    SlidersHorizontal,
    Star,
    X
  } from '@lucide/svelte';
  import { Search as SearchIcon } from '@jis3r/icons';
  import CuedIcon from '$lib/components/icons/CuedIcon.svelte';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import { searchNotes, type SearchHit } from '$lib/api';
  import { toErrorMessage } from '$lib/api/errors';
  import { splitByRanges } from '$lib/api/search-matcher';
  import LoadFailed from '$lib/components/LoadFailed.svelte';
  import NoteKindIcon from '$lib/components/NoteKindIcon.svelte';
  import FilterChip from '$lib/components/filter-chips/FilterChip.svelte';
  import { formatNoteDateTime } from '$lib/date-time';
  import { NoteKindEnum } from '$lib/api/notes';
  import { folderPathLabel } from '$lib/notes/folder-path';
  import { requestOpenNote } from '$lib/stores/open-note-intent.svelte';
  import { tree } from '$lib/stores/tree.svelte';
  import { notesUnread } from '$lib/sync/pull-progress.svelte';
  import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
  import { closeSearch, searchDialog } from './store.svelte';
  import {
    EMPTY_NOTE_SEARCH_FILTERS,
    exactFilterValue,
    hasActiveNoteSearchFilters,
    kindFilterOptions,
    matchesSearchFilters,
    recentNotes,
    suggestFilterValues,
    tagFilterOptions,
    toSearchFilters,
    type FilterOption,
    type NoteSearchFilters
  } from './filters';
  import {
    completeFilterKey,
    parseFilterToken,
    replaceWord,
    stripFilterTokens,
    wordAt,
    type Word
  } from './query-tokens';
  import { kindLabel } from './kind-label';
  import SearchFilterPanel from './SearchFilterPanel.svelte';
  import SearchSuggestions from './SearchSuggestions.svelte';
  import { shortName } from '$lib/utils';

  const RECENT_LIMIT = 20;
  const SUGGESTION_LIMIT = 50;
  /** Has to overflow the list, or it could not scroll to draw more: it is
   *  640 px high at most, a result 36 at least. */
  const ROWS_AT_A_TIME = 30;
  const BUILT_IN_KINDS: string[] = Object.values(NoteKindEnum);

  let query = $state('');
  let debouncedQuery = $state('');
  let hits = $state<SearchHit[]>([]);
  let loading = $state(false);
  let failure = $state<string | null>(null);
  // Counted up to run the same search again.
  let attempt = $state(0);
  let selectedIndex = $state(0);
  let drawnRows = $state(ROWS_AT_A_TIME);
  let inputEl: HTMLInputElement | null = $state(null);
  let listEl: HTMLDivElement | null = $state(null);
  let filters = $state<NoteSearchFilters>({ ...EMPTY_NOTE_SEARCH_FILTERS });
  // Fixed per opening, so the edit windows don't drift while it is open.
  let openedAt = $state(Date.now());
  let caret = $state(0);
  let suggestionIndex = $state(0);
  // The ghost completion lines up with the text only while nothing scrolls.
  let inputFits = $state(true);

  const searchText = $derived(stripFilterTokens(query).trim());
  // From the live text, so Enter right after typing can't open a recent note.
  const browsing = $derived(searchText.length === 0);
  const filtering = $derived(hasActiveNoteSearchFilters(filters));
  const searchFilters = $derived(toSearchFilters(filters, openedAt));
  const rows = $derived<SearchHit[]>(
    browsing
      ? recentNotes(
          Object.values(tree.notesById),
          searchFilters,
          RECENT_LIMIT
        ).map((note) => ({
          note,
          snippet: '',
          title_matches: [],
          snippet_matches: []
        }))
      : // The hits from before a new filter, until the search with it answers.
        hits.filter((hit) => matchesSearchFilters(hit.note, searchFilters))
  );

  const kindOptions = $derived(
    kindFilterOptions(Object.values(tree.notesById), BUILT_IN_KINDS, kindLabel)
  );
  const tagOptions = $derived(tagFilterOptions(Object.values(tree.notesById)));

  const word = $derived(wordAt(query, caret));
  const token = $derived(parseFilterToken(word.text));
  const matches = $derived(
    token
      ? suggestFilterValues(
          token.key === 'tag' ? tagOptions : kindOptions,
          token.value,
          token.key === 'tag' ? filters.tags : filters.kinds,
          SUGGESTION_LIMIT + 1
        )
      : []
  );
  const suggestions = $derived(matches.slice(0, SUGGESTION_LIMIT));
  const ghost = $derived.by(() => {
    if (!inputFits || caret !== query.length) return '';
    if (!token) {
      const key = completeFilterKey(word.text);
      return key ? key.slice(word.text.length) : '';
    }
    const top = suggestions[suggestionIndex];
    if (!top) return '';
    const full = top.key === 'tag' ? top.value : top.label;
    return full.toLowerCase().startsWith(token.value.toLowerCase())
      ? full.slice(token.value.length)
      : '';
  });

  const pills = $derived([
    ...filters.kinds.map((kind) => ({
      id: `type:${kind}`,
      kind,
      label: kindLabel(kind),
      remove: () =>
        setFilters({ kinds: filters.kinds.filter((k) => k !== kind) })
    })),
    ...filters.tags.map((tag) => ({
      id: `tag:${tag}`,
      kind: null,
      label: `#${tag}`,
      remove: () => setFilters({ tags: filters.tags.filter((t) => t !== tag) })
    })),
    ...(filters.editedWithin
      ? [
          {
            id: 'edited',
            kind: null,
            label: `${tUi('search.filter.edited')}: ${tUi(`search.filter.edited.${filters.editedWithin}`)}`,
            remove: () => setFilters({ editedWithin: null })
          }
        ]
      : []),
    ...(filters.favouritesOnly
      ? [
          {
            id: 'favourites',
            kind: null,
            label: tUi('search.filter.favourites'),
            remove: () => setFilters({ favouritesOnly: false })
          }
        ]
      : [])
  ]);

  function setFilters(patch: Partial<NoteSearchFilters>) {
    filters = { ...filters, ...patch };
    selectFirst();
  }

  /** For a new list. One that is scrolled down keeps its place, and so the
   *  rows it takes to get there. The first ones cover half a screen more. */
  function selectFirst() {
    selectedIndex = 0;
    if (!listEl || listEl.scrollTop <= listEl.clientHeight / 2)
      drawnRows = ROWS_AT_A_TIME;
  }

  function drawMoreNearEnd() {
    if (!listEl) return;
    const { scrollHeight, scrollTop, clientHeight } = listEl;
    if (scrollHeight - scrollTop < 2 * clientHeight)
      drawnRows = Math.min(drawnRows, rows.length) + ROWS_AT_A_TIME;
  }

  function syncCaret() {
    if (!inputEl) return;
    caret = inputEl.selectionStart ?? query.length;
    inputFits = inputEl.scrollWidth <= inputEl.clientWidth;
  }

  async function setQuery(text: string, at: number) {
    query = text;
    caret = at;
    suggestionIndex = 0;
    await tick();
    inputEl?.focus();
    inputEl?.setSelectionRange(at, at);
    syncCaret();
  }

  function onInput(e: Event & { currentTarget: HTMLInputElement }) {
    query = e.currentTarget.value;
    suggestionIndex = 0;
    syncCaret();
    // A space after an exact `tag:x` or `type:x` finishes it.
    if (!(e instanceof InputEvent) || e.data !== ' ') return;
    const done = wordAt(query, caret - 1);
    const t = parseFilterToken(done.text);
    if (!t?.value) return;
    const option = exactFilterValue(
      t.key === 'tag' ? tagOptions : kindOptions,
      t.value
    );
    if (option) applyOption(option, done);
  }

  /** Turns the word into a filter and takes it out of the text. */
  function applyOption(option: FilterOption, at: Word) {
    if (option.key === 'tag') {
      if (!filters.tags.includes(option.value))
        setFilters({ tags: [...filters.tags, option.value] });
    } else if (!filters.kinds.includes(option.value)) {
      setFilters({ kinds: [...filters.kinds, option.value] });
    }
    let { text, caret: next } = replaceWord(query, at, '');
    // Ready for the next word.
    if (text && next === text.length) {
      text += ' ';
      next += 1;
    }
    void setQuery(text, next);
  }

  function clearFilters() {
    setFilters(EMPTY_NOTE_SEARCH_FILTERS);
    // The button goes away, and the focus with it.
    inputEl?.focus();
  }

  function clearQuery() {
    void setQuery('', 0);
  }

  function addTagWord() {
    const head = query.trimEnd();
    const text = `${head}${head ? ' ' : ''}tag:`;
    void setQuery(text, text.length);
  }

  function moveSuggestion(delta: number) {
    if (suggestions.length === 0) return;
    suggestionIndex =
      (suggestionIndex + delta + suggestions.length) % suggestions.length;
    listEl
      ?.querySelector(`[data-suggestion-index="${suggestionIndex}"]`)
      ?.scrollIntoView({ block: 'nearest' });
  }

  // 100ms debounce — covers fast typists without piling up Rust calls.
  let debounceTimer: ReturnType<typeof setTimeout> | null = null;
  $effect(() => {
    const q = searchText;
    if (debounceTimer) clearTimeout(debounceTimer);
    debounceTimer = setTimeout(() => {
      debouncedQuery = q;
    }, 100);
  });
  onDestroy(() => {
    if (debounceTimer) clearTimeout(debounceTimer);
  });

  // Sequence-guarded fetch so a slow earlier query can't clobber a faster
  // recent one. The current "in-flight" id is bumped on every $effect run;
  // any resolved promise older than the current id discards its result.
  let inflightSeq = 0;
  $effect(() => {
    const q = debouncedQuery.trim();
    const wanted = searchFilters;
    void attempt;
    inflightSeq += 1;
    failure = null;
    if (!q) {
      hits = [];
      loading = false;
      untrack(selectFirst);
      return;
    }
    const mine = inflightSeq;
    loading = true;
    // The previous query's hits stay up until this one's first batch.
    let first = true;
    const show = (batch: SearchHit[]) => {
      if (mine !== inflightSeq) return;
      hits = first ? batch : [...hits, ...batch];
      if (first) selectFirst();
      first = false;
    };
    searchNotes(q, wanted, show)
      .then((result) => {
        if (mine !== inflightSeq) return;
        if (first) show(result);
        loading = false;
      })
      .catch((err) => {
        if (mine !== inflightSeq) return;
        console.error('[search] failed', err);
        hits = [];
        failure = toErrorMessage(err);
        loading = false;
      });
  });

  function retry() {
    attempt += 1;
    inputEl?.focus();
  }

  /**
   * Wipe the previous session's state so the dialog opens clean every
   * time. Called synchronously from `onOpenChange` when bits-ui
   * transitions to open — this is intentional. The earlier
   * `$effect(() => { if (searchDialog.open) … })` form deferred the
   * reset to the next microtask, which races the user's first keystroke:
   * if they type before the microtask drains, `query = ''` wipes the
   * just-typed character. Doing the reset inline with the open
   * transition removes the race entirely.
   */
  function resetState() {
    query = '';
    debouncedQuery = '';
    hits = [];
    selectedIndex = 0;
    drawnRows = ROWS_AT_A_TIME;
    filters = { ...EMPTY_NOTE_SEARCH_FILTERS };
    openedAt = Date.now();
    caret = 0;
    suggestionIndex = 0;
  }

  /**
   * bits-ui's FocusScope tries to focus the first tabbable descendant
   * on open. The input usually IS that descendant — but to keep the
   * order deterministic across browsers (and to `select()` any
   * prefilled value), we take the open-focus event ourselves and
   * point focus at the input directly. `tick()` guarantees Svelte's
   * render cycle has committed the dialog DOM and resolved
   * `bind:this={inputEl}` before we call `focus()`.
   */
  async function handleOpenAutoFocus(e: Event) {
    e.preventDefault();
    await tick();
    inputEl?.focus();
  }

  function moveSelection(delta: number) {
    if (rows.length === 0) return;
    selectedIndex = (selectedIndex + delta + rows.length) % rows.length;
    if (selectedIndex >= drawnRows)
      flushSync(() => (drawnRows = selectedIndex + ROWS_AT_A_TIME));
    scrollSelectedIntoView();
  }

  /** Before the browser scrolls to the last row or the dialog focuses it. */
  function drawAllForLastRow(e: KeyboardEvent) {
    const inList = listEl?.contains(e.target as Node);
    if (inList ? e.key === 'End' : e.key === 'Tab' && e.shiftKey)
      flushSync(() => (drawnRows = Math.max(drawnRows, rows.length)));
  }

  function scrollSelectedIntoView() {
    if (!listEl) return;
    const el = listEl.querySelector(
      `[data-result-index="${selectedIndex}"]`
    ) as HTMLElement | null;
    el?.scrollIntoView({ block: 'nearest' });
  }

  function activate(index: number) {
    const hit = rows[index];
    if (!hit) return;
    closeSearch();
    requestOpenNote(hit.note.id, { preview: true });
  }

  function onKeydown(e: KeyboardEvent) {
    const inInput = e.target === inputEl;
    if (token) {
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        e.preventDefault();
        moveSuggestion(e.key === 'ArrowDown' ? 1 : -1);
      } else if (
        inInput &&
        (e.key === 'Enter' || (e.key === 'Tab' && !e.shiftKey))
      ) {
        e.preventDefault();
        const option = suggestions[suggestionIndex];
        if (option) applyOption(option, word);
      }
      return;
    }
    if (inInput && e.key === 'Tab' && !e.shiftKey) {
      const key = completeFilterKey(word.text);
      if (!key) return;
      e.preventDefault();
      const next = replaceWord(query, word, key);
      void setQuery(next.text, next.caret);
    } else if (
      inInput &&
      e.key === 'Backspace' &&
      inputEl?.selectionStart === 0 &&
      inputEl.selectionEnd === 0 &&
      pills.length > 0
    ) {
      e.preventDefault();
      pills[pills.length - 1].remove();
    } else if (e.key === 'ArrowDown') {
      e.preventDefault();
      moveSelection(1);
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      moveSelection(-1);
    } else if (e.key === 'Enter') {
      // Enter on a filter chip toggles the chip.
      if (!inInput) return;
      e.preventDefault();
      activate(selectedIndex);
    }
    // Esc is handled by bits-ui Dialog, except over a half-typed filter.
  }

  function onEscape(e: KeyboardEvent) {
    if (!token) return;
    e.preventDefault();
    const next = replaceWord(query, word, '');
    void setQuery(next.text, next.caret);
  }

  function pathLabel(parentId: string | null): string {
    return folderPathLabel(parentId, tree.collectionsById);
  }
</script>

<Dialog.Root
  bind:open={searchDialog.open}
  onOpenChange={(o: boolean) => {
    if (o) {
      // Sync reset BEFORE the user can type. See `resetState()` above
      // for why this doesn't live in a $effect.
      resetState();
    } else {
      closeSearch();
    }
  }}
>
  <Dialog.Portal>
    <Dialog.Overlay
      class="fixed inset-0 z-350 bg-scrim backdrop-blur-sm data-[state=open]:animate-in data-[state=closed]:animate-out data-[state=closed]:fade-out-0 data-[state=open]:fade-in-0"
    />
    <Dialog.Content
      onkeydown={onKeydown}
      onkeydowncapture={drawAllForLastRow}
      onEscapeKeydown={onEscape}
      onOpenAutoFocus={handleOpenAutoFocus}
      class="filter-chips-touch fixed left-1/2 top-[8vh] z-350 flex max-h-[min(72vh,640px)] w-[min(720px,94vw)] -translate-x-1/2 flex-col overflow-hidden rounded-lg border border-border bg-background text-foreground shadow-xl focus:outline-none"
    >
      <Dialog.Title class="sr-only">{tUi('search.open')}</Dialog.Title>

      <header class="flex items-center gap-2 border-b border-border px-3 py-2">
        <!--
          The magnifier animates on each burst of typing rather than on
          hover: it's the one moment in this dialog where motion tracks
          what the user is doing.
        -->
        <CuedIcon
          icon={SearchIcon}
          cue={query}
          class="shrink-0 text-muted-foreground"
        />
        <!-- svelte-ignore a11y_no_static_element_interactions -->
        <div
          class="flex min-w-0 flex-1 flex-wrap items-center gap-1 py-1 sm:py-0.5"
          onmousedown={(e) => {
            if ((e.target as Element).closest('button')) e.preventDefault();
          }}
        >
          {#each pills as pill (pill.id)}
            <FilterChip
              active
              onclick={pill.remove}
              label={tUi('search.filter.remove').replace('{name}', pill.label)}
              title={tUi('search.filter.remove').replace('{name}', pill.label)}
            >
              {#if pill.kind}<NoteKindIcon kind={pill.kind} />{/if}
              {#if pill.id === 'favourites'}<Star aria-hidden="true" />{/if}
              <span class={pill.id.startsWith('tag:') ? 'font-mono' : ''}
                >{pill.label}</span
              >
              <X aria-hidden="true" />
            </FilterChip>
          {/each}
          <div class="relative min-w-32 flex-1">
            <input
              bind:this={inputEl}
              value={query}
              oninput={onInput}
              onkeyup={syncCaret}
              onclick={syncCaret}
              onselect={syncCaret}
              type="text"
              spellcheck="false"
              autocomplete="off"
              placeholder={pills.length ? '' : tUi('search.notes.placeholder')}
              aria-label={tUi('search.notes.label')}
              class="h-9 w-full bg-transparent text-base leading-[normal] placeholder:text-muted-foreground focus:outline-none sm:h-7 sm:text-sm sm:leading-[normal]"
            />
            {#if ghost}
              <div
                class="pointer-events-none absolute inset-0 flex items-center overflow-hidden whitespace-pre text-base leading-[normal] sm:text-sm sm:leading-[normal]"
                aria-hidden="true"
              >
                <span class="invisible">{query}</span><span
                  class="text-muted-foreground/70">{ghost}</span
                ><kbd
                  class="ml-2 hidden rounded border border-border bg-muted px-1 font-sans text-[10px] leading-4 text-muted-foreground sm:inline"
                  >Tab</kbd
                >
              </div>
            {/if}
          </div>
        </div>
        <button
          type="button"
          class="relative grid size-11 shrink-0 place-items-center rounded-md transition-colors hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring sm:size-8 {searchDialog.filtersOpen ||
          filtering
            ? 'bg-accent-brand/10 text-accent-brand'
            : 'text-muted-foreground'}"
          title={tUi('search.filter.toggle')}
          aria-label={tUi('search.filter.toggle')}
          aria-expanded={searchDialog.filtersOpen}
          onmousedown={(e) => e.preventDefault()}
          onclick={() => (searchDialog.filtersOpen = !searchDialog.filtersOpen)}
        >
          <SlidersHorizontal class="size-4" />
          {#if pills.length > 0}
            <span
              class="absolute -right-0.5 -top-0.5 grid h-3.5 min-w-3.5 place-items-center rounded-full bg-accent-brand px-0.5 text-[9px] font-semibold leading-none text-accent-brand-foreground"
              aria-hidden="true">{pills.length}</span
            >
          {/if}
        </button>
        {#if filtering}
          <button
            type="button"
            class="grid size-11 shrink-0 place-items-center rounded-md text-muted-foreground hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring sm:size-8"
            title={tUi('search.filter.clear')}
            aria-label={tUi('search.filter.clear')}
            onmousedown={(e) => e.preventDefault()}
            onclick={clearFilters}
          >
            <RotateCcw class="size-4" />
          </button>
        {/if}
        <Dialog.Close
          class="grid size-11 shrink-0 place-items-center rounded-md text-muted-foreground hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring sm:size-8"
          aria-label={tUi('search.close')}
        >
          <X class="size-4" />
        </Dialog.Close>
      </header>

      {#if searchDialog.filtersOpen}
        <SearchFilterPanel
          {filters}
          kinds={kindOptions}
          hasTags={tagOptions.length > 0}
          onChange={setFilters}
          onAddTag={addTagWord}
        />
      {/if}

      <div
        bind:this={listEl}
        class="min-h-0 flex-1 overflow-y-auto"
        onscroll={drawMoreNearEnd}
      >
        {#if token}
          <SearchSuggestions
            filterKey={token.key}
            typed={token.value}
            options={suggestions}
            truncated={matches.length > SUGGESTION_LIMIT}
            selectedIndex={suggestionIndex}
            onPick={(option) => applyOption(option, word)}
            onHover={(i) => (suggestionIndex = i)}
          />
        {:else if !browsing && (loading || debouncedQuery !== searchText) && rows.length === 0}
          <p class="px-4 py-8 text-center text-sm text-muted-foreground">…</p>
        {:else if !browsing && failure !== null}
          <LoadFailed
            class="items-center px-4 py-8 text-center text-sm"
            message={tUiFormat('search.failed', { error: failure })}
            onRetry={retry}
          />
        {:else if rows.length === 0}
          <EmptyState
            class="px-4 py-8 text-sm"
            message={browsing
              ? filtering
                ? (notesUnread() ?? tUi('search.filter.noMatches'))
                : tUi('search.empty')
              : tUiFormat(
                  filtering ? 'search.noResults.filtered' : 'search.noResults',
                  { query: shortName(searchText) }
                )}
            actions={[
              ...(browsing
                ? []
                : [{ label: tUi('search.clear'), run: clearQuery }]),
              ...(filtering
                ? [{ label: tUi('search.filter.clear'), run: clearFilters }]
                : [])
            ]}
          />
        {:else}
          {#if browsing}
            <h3
              class="px-3 pb-1 pt-3 text-[11px] font-medium uppercase tracking-wider text-muted-foreground"
            >
              {tUi('search.recent')}
            </h3>
          {/if}
          <ul class="flex flex-col py-1">
            {#each rows.slice(0, drawnRows) as hit, i (hit.note.id)}
              {@const isActive = i === selectedIndex}
              {@const path = pathLabel(hit.note.parent_collection_id)}
              {@const titleParts = splitByRanges(
                hit.note.title,
                hit.note.title.length > 0 ? hit.title_matches : []
              )}
              {@const snippetParts = splitByRanges(
                hit.snippet,
                hit.snippet_matches
              )}
              <li aria-setsize={rows.length} aria-posinset={i + 1}>
                <button
                  type="button"
                  data-result-index={i}
                  onmouseenter={() => (selectedIndex = i)}
                  onclick={() => activate(i)}
                  class="flex w-full flex-col items-start gap-1 border-l-2 px-3 text-left text-sm transition-colors {browsing
                    ? 'py-1.5'
                    : 'py-2'} {isActive
                    ? 'border-accent-brand bg-accent-brand/10 text-foreground'
                    : 'border-transparent text-foreground hover:bg-accent/60'}"
                >
                  <span class="flex w-full items-center gap-2">
                    <NoteKindIcon
                      kind={hit.note.note_kind}
                      class="size-4 shrink-0 text-muted-foreground"
                    />
                    <span
                      class="min-w-0 truncate {browsing
                        ? 'font-medium'
                        : 'flex-1 font-semibold'}"
                    >
                      {#each titleParts as part}
                        {#if part.highlight}
                          <mark
                            class="rounded-sm text-foreground {isActive
                              ? 'bg-accent-brand/40'
                              : 'bg-accent-brand/30'}">{part.text}</mark
                          >
                        {:else}{part.text}{/if}
                      {/each}
                    </span>
                    {#if browsing}
                      <span
                        class="flex min-w-0 flex-1 items-center gap-1 text-xs text-muted-foreground"
                      >
                        {#if path}
                          <Folder class="size-3 shrink-0 text-folder-icon" />
                          <span class="truncate">{path}</span>
                        {/if}
                      </span>
                    {/if}
                    <span
                      class="shrink-0 text-xs tabular-nums text-muted-foreground"
                      >{formatNoteDateTime(hit.note.modified)}</span
                    >
                  </span>
                  {#if hit.snippet}
                    <span
                      class="line-clamp-2 pl-6 text-[13px] leading-[18px] text-muted-foreground sm:text-sm sm:leading-5"
                    >
                      {#each snippetParts as part}
                        {#if part.highlight}
                          <mark
                            class="rounded-sm font-medium text-foreground {isActive
                              ? 'bg-accent-brand/40'
                              : 'bg-accent-brand/30'}">{part.text}</mark
                          >
                        {:else}{part.text}{/if}
                      {/each}
                    </span>
                  {/if}
                  {#if path && !browsing}
                    <span
                      class="flex items-center gap-1 pl-6 text-xs text-muted-foreground"
                    >
                      <Folder class="size-3 shrink-0 text-folder-icon" />
                      <span class="truncate">{path}</span>
                    </span>
                  {/if}
                </button>
              </li>
            {/each}
          </ul>
        {/if}
      </div>

      <footer
        class="hidden shrink-0 items-center justify-between gap-4 border-t border-border px-3 py-2 text-xs text-muted-foreground sm:flex"
      >
        <span>{tUi('search.syntaxHint')}</span>
        <span>{tUi('search.hint')}</span>
      </footer>
    </Dialog.Content>
  </Dialog.Portal>
</Dialog.Root>
