import { describe, expect, it, vi } from 'vitest';
import { preferStoredValues, recordFormInput } from './form-values';

describe('preferStoredValues', () => {
  const storage = (values: Record<string, object>) => ({
    getRawValue: (id: string) => values[id]
  });

  it("drops the file's text only from fields with a stored value", () => {
    const fields = preferStoredValues(
      ['emptied', 'untouched'].map((id) => ({
        id,
        fieldType: 'Tx',
        textContent: ['from the file']
      })),
      storage({ emptied: { value: '' } })
    );
    expect(fields).toEqual([
      { id: 'emptied', fieldType: 'Tx' },
      { id: 'untouched', fieldType: 'Tx', textContent: ['from the file'] }
    ]);
  });

  it('gives pdf.js the choice of a list as an array', () => {
    const values = {
      one: { value: '10' },
      none: { value: null },
      many: { value: ['a', 'b'] }
    };
    preferStoredValues(
      Object.keys(values).map((id) => ({ id, fieldType: 'Ch' })),
      storage(values)
    );
    expect(values).toEqual({
      one: { value: ['10'] },
      none: { value: [] },
      many: { value: ['a', 'b'] }
    });
  });
});

describe('recordFormInput', () => {
  it('records what the user enters and not what drawing the form sets', () => {
    const setValue = vi.fn();
    const storage = { setValue };
    const record = vi.fn();
    const host = document.createElement('div');
    const radio = host.appendChild(document.createElement('input'));
    recordFormInput(storage, host, record);

    storage.setValue('drawn', { value: false });
    radio.addEventListener('change', () =>
      storage.setValue('chosen', { value: true })
    );
    radio.dispatchEvent(new Event('change', { bubbles: true }));
    storage.setValue('drawn again', { value: false });

    expect(setValue).toHaveBeenCalledTimes(3);
    expect(record.mock.calls).toEqual([['chosen', { value: true }]]);
  });
});
