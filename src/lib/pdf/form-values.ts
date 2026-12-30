import type { PdfFormValue } from './types';
import {
  clonePdfFormValue,
  type PdfAnnotationStorage,
  type PdfDocument
} from './viewer-helpers';

type PdfPage = Awaited<ReturnType<PdfDocument['getPage']>>;
type FormStorage = Pick<PdfAnnotationStorage, 'getRawValue'>;
interface PdfFieldData {
  id: string;
  fieldType?: string | null;
  textContent?: string[];
}

/**
 * pdf.js draws a text field with the text of the file's own appearance, also
 * when another value is stored. In a list it looks for each option inside the
 * stored value, so "10" also selects "1" unless the value is an array.
 */
export function preferStoredValues<T extends PdfFieldData>(
  fields: T[],
  storage: FormStorage
): T[] {
  for (const field of fields) {
    const stored = storage.getRawValue(field.id) as PdfFormValue | undefined;
    if (!stored || !('value' in stored)) continue;
    if (field.fieldType === 'Tx') delete field.textContent;
    if (field.fieldType === 'Ch' && !Array.isArray(stored.value))
      stored.value = stored.value === null ? [] : [stored.value];
  }
  return fields;
}

/** Makes every drawing of the page's form show the stored values. */
export function showStoredFormValues(page: PdfPage, storage: FormStorage) {
  const load: PdfPage['getAnnotations'] =
    Object.getPrototypeOf(page).getAnnotations;
  page.getAnnotations = async (params) =>
    preferStoredValues(await load.call(page, params), storage);
}

/**
 * Calls `record` with what the user enters into the form. pdf.js also sets
 * values while it draws: a chosen radio button turns the others of its group
 * off. Stored, those would overwrite what someone else chose in the meantime.
 */
export function recordFormInput(
  storage: Pick<PdfAnnotationStorage, 'setValue'>,
  host: HTMLElement,
  record: (id: string, value: PdfFormValue) => void
) {
  let last: Event | null = null;
  const remember = (event: Event) => (last = event);
  for (const type of ['input', 'change', 'click'])
    host.addEventListener(type, remember, { capture: true });
  // Null again once the event has been handled.
  const fromUser = () => !!last?.currentTarget;

  const setValue = storage.setValue.bind(storage);
  storage.setValue = (id: string, value: object) => {
    setValue(id, value);
    const entered = fromUser() && clonePdfFormValue(value);
    if (entered) record(id, entered);
  };
}
