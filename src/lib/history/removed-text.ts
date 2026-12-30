import * as Y from 'yjs';

/** Fewer characters than this are a correction, not a loss. */
const REMOVED_TEXT_MIN = 10;

/**
 * Watches for peers removing text that this editor wrote since the note's last
 * version, as when somebody else in the room restores an older one. No version
 * would ever hold that text.
 *
 * `document` is read while the editor still shows the note as it was, and
 * `onRemoved` gets that document, once per version however many updates the
 * removal takes.
 */
export function watchRemovedText<Document>(
  doc: Y.Doc,
  options: {
    isPeer(origin: unknown): boolean;
    document(): Document | null;
    onRemoved(before: Document): void;
  }
) {
  /** Clock of the first character that is in no version. */
  let unkeptFrom = 0;
  let removed = 0;
  let before: Document | null = null;

  /** The note as it is now is in a version. */
  function kept() {
    unkeptFrom = Y.getState(doc.store, doc.clientID);
    removed = 0;
    before = null;
  }

  function onTransaction(transaction: Y.Transaction) {
    if (!options.isPeer(transaction.origin)) {
      // What is written here from now on belongs in the version too.
      before = null;
      return;
    }
    let characters = 0;
    Y.iterateDeletedStructs(transaction, transaction.deleteSet, (struct) => {
      if (
        struct instanceof Y.Item &&
        struct.id.client === doc.clientID &&
        struct.content instanceof Y.ContentString
      )
        characters += Math.max(
          0,
          struct.length - Math.max(0, unkeptFrom - struct.id.clock)
        );
    });
    if (characters === 0) return;
    before ??= options.document();
    removed += characters;
    if (removed < REMOVED_TEXT_MIN || before === null) return;
    const document = before;
    kept();
    options.onRemoved(document);
  }

  doc.on('beforeObserverCalls', onTransaction);
  return {
    kept,
    /** The last version could not be stored, or is of the note as it opened. */
    notKept() {
      unkeptFrom = 0;
    },
    stop: () => doc.off('beforeObserverCalls', onTransaction)
  };
}
