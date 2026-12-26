import { describe, expect, it } from 'vitest';
import { createNote } from './notes';
import { noteContentStats } from './content-stats';

describe('content stats API (browser fallback)', () => {
  it('counts words and attachments of a saved markdown note', async () => {
    const note = await createNote({
      title: 'Stats wrapper',
      body: '# Heading\n\nHello **wide** world ![](asset:mindstream/a)'
    });

    expect(await noteContentStats(note.id)).toEqual({
      words: 4,
      attachments: 1
    });
  });

  it('returns zero for a missing note', async () => {
    expect(await noteContentStats('missing-note')).toEqual({
      words: 0,
      attachments: 0
    });
  });
});
