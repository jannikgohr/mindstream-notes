import { expect, test, type Page } from '@playwright/test';
import { readFile } from 'node:fs/promises';
import { PDFDocument } from 'pdf-lib';
import { openDetailsPanel } from './details-panel';
import { boot, treeItem } from './editor-helpers';

/** A form whose fields all have a value in the file already. */
async function filledForm() {
  const pdf = await PDFDocument.create();
  const sheet = pdf.addPage([612, 792]);
  const form = pdf.getForm();
  const place = (y: number, height = 20) => ({
    x: 50,
    y,
    width: 200,
    height
  });

  for (const [name, y] of [
    ['name', 740],
    ['nickname', 710]
  ] as const) {
    const field = form.createTextField(name);
    field.setText(`file ${name}`);
    field.addToPage(sheet, place(y));
  }
  const notes = form.createTextField('notes');
  notes.enableMultiline();
  notes.setText('file notes');
  notes.addToPage(sheet, place(640, 50));

  for (const [name, y] of [
    ['agree', 600],
    ['newsletter', 570]
  ] as const) {
    const box = form.createCheckBox(name);
    box.addToPage(sheet, { ...place(y), width: 20 });
    if (name === 'agree') box.check();
  }

  const size = form.createRadioGroup('size');
  for (const [index, option] of ['small', 'medium', 'large'].entries())
    size.addOptionToPage(option, sheet, {
      ...place(540),
      x: 50 + index * 40,
      width: 20
    });
  size.select('small');

  const count = form.createDropdown('count');
  count.setOptions(['1', '10', '100', '0']);
  count.select('1');
  count.addToPage(sheet, place(500));

  const colors = form.createOptionList('colors');
  colors.enableMultiselect();
  colors.setOptions(['red', 'green', 'dark green', 'blue']);
  colors.select(['red']);
  colors.addToPage(sheet, place(420, 60));

  const city = form.createOptionList('city');
  city.setOptions(['Bern', 'Basel', 'Zurich']);
  city.select('Bern');
  city.addToPage(sheet, place(340, 60));
  return pdf.save();
}

async function openPdf(page: Page, bytes: Uint8Array) {
  const dataTransfer = await page.evaluateHandle((content) => {
    const data = new DataTransfer();
    data.items.add(
      new File([new Uint8Array(content)], 'Form.pdf', {
        type: 'application/pdf'
      })
    );
    return data;
  }, Array.from(bytes));
  const banner = page.getByRole('banner');
  await banner.dispatchEvent('dragover', { dataTransfer });
  await banner.dispatchEvent('drop', { dataTransfer });
}

const field = (page: Page, name: string) =>
  page.locator(`.pdf-page-buffer-active [name="${name}"]`);

/** What each field shows. */
const shown = (page: Page) =>
  page.locator('.pdf-page-buffer-active .annotationLayer').evaluate((layer) => {
    const values: Record<string, unknown> = {};
    const texts = 'input[type=text], textarea';
    for (const element of layer.querySelectorAll<HTMLInputElement>(texts))
      values[element.name] = element.value;
    for (const box of layer.querySelectorAll<HTMLInputElement>(
      'input[type=checkbox]'
    ))
      values[box.name] = box.checked;
    values.size = [
      ...layer.querySelectorAll<HTMLInputElement>('input[type=radio]')
    ].map((radio) => radio.checked);
    for (const list of layer.querySelectorAll('select'))
      values[list.name] = [...list.selectedOptions].map(
        (option) => option.value
      );
    return values;
  });

async function reopen(page: Page) {
  await page.getByRole('button', { name: 'Close Form', exact: true }).click();
  await expect(page.locator('.annotationLayer')).toHaveCount(0);
  await treeItem(page, 'Form').click();
  await expect(field(page, 'name')).toBeVisible();
}

const FILE_VALUES = {
  name: 'file name',
  nickname: 'file nickname',
  notes: 'file notes',
  agree: true,
  newsletter: false,
  size: [true, false, false],
  count: ['1'],
  colors: ['red'],
  city: ['Bern']
};

const NEW_VALUES = {
  name: 'new name',
  nickname: '',
  notes: 'new\nnotes',
  agree: false,
  newsletter: true,
  size: [false, true, false],
  count: ['10'],
  colors: ['dark green', 'blue'],
  city: ['Zurich']
};

test.beforeEach(async ({ page }) => {
  await boot(page);
  await openPdf(page, await filledForm());
  await expect(field(page, 'name')).toBeVisible();
});

/** Do what makes the viewer draw the page again, and wait until it has. */
async function redrawn(page: Page, action: () => Promise<unknown>) {
  const drawn = await field(page, 'name').elementHandle();
  await action();
  await page.waitForFunction((element) => !element!.isConnected, drawn);
}

async function refill(page: Page) {
  await field(page, 'name').fill(NEW_VALUES.name);
  await field(page, 'nickname').fill(NEW_VALUES.nickname);
  await field(page, 'notes').fill(NEW_VALUES.notes);
  await field(page, 'agree').uncheck();
  await field(page, 'newsletter').check();
  await field(page, 'size').nth(1).check();
  await field(page, 'count').selectOption(NEW_VALUES.count);
  await field(page, 'colors').selectOption(NEW_VALUES.colors);
  await field(page, 'city').selectOption(NEW_VALUES.city);
}

test('a refilled form shows the new values after zooming and reopening', async ({
  page
}) => {
  expect(await shown(page)).toEqual(FILE_VALUES);
  await refill(page);
  expect.soft(await shown(page)).toEqual(NEW_VALUES);

  await redrawn(page, () =>
    page.getByRole('button', { name: 'Zoom in' }).click()
  );
  expect.soft(await shown(page)).toEqual(NEW_VALUES);

  await reopen(page);
  expect.soft(await shown(page)).toEqual(NEW_VALUES);

  // pdf.js puts the text it remembers back when the field loses the focus.
  await field(page, 'name').focus();
  await field(page, 'nickname').focus();
  await field(page, 'notes').focus();
  await field(page, 'name').focus();
  expect.soft(await shown(page)).toEqual(NEW_VALUES);
});

test('an annotated export has the new values of a refilled form', async ({
  page
}) => {
  await refill(page);
  await reopen(page);
  await treeItem(page, 'Form').click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Export', exact: true }).hover();
  const pending = page.waitForEvent('download');
  await page
    .getByRole('menuitem', { name: 'Annotated PDF', exact: true })
    .click();
  const pdf = await PDFDocument.load(
    await readFile((await (await pending).path())!)
  );
  const form = pdf.getForm();
  expect({
    name: form.getTextField('name').getText(),
    nickname: form.getTextField('nickname').getText() ?? '',
    notes: form.getTextField('notes').getText(),
    agree: form.getCheckBox('agree').isChecked(),
    newsletter: form.getCheckBox('newsletter').isChecked(),
    size: form.getRadioGroup('size').getSelected(),
    count: form.getDropdown('count').getSelected(),
    colors: form.getOptionList('colors').getSelected(),
    city: form.getOptionList('city').getSelected()
  }).toEqual({ ...NEW_VALUES, size: 'medium' });
});

test('restoring a version shows the values the form had then', async ({
  page
}) => {
  // The panel makes the viewer narrower.
  await redrawn(page, () => openDetailsPanel(page));
  const refresh = page.getByRole('button', { name: 'Refresh history' });
  // A version is made of what is saved.
  const saved = page.getByLabel('Saved', { exact: true });
  await field(page, 'name').fill('first name');
  await expect(saved).toBeVisible();
  await refresh.click();
  await expect(page.getByText('Note created')).toBeVisible();
  await refill(page);
  await expect(saved).toBeVisible();
  await refresh.click();
  await expect(page.getByText('Edited', { exact: true })).toBeVisible();

  await page.getByRole('button', { name: /Note created/ }).click();
  await page.getByRole('button', { name: 'Restore this version' }).click();
  await page
    .getByRole('alertdialog')
    .getByRole('button', { name: 'Restore', exact: true })
    .click();
  await expect
    .poll(() => shown(page))
    .toEqual({ ...FILE_VALUES, name: 'first name' });
  await page
    .getByRole('status')
    .getByRole('button', { name: 'Undo', exact: true })
    .click();
  await expect.poll(() => shown(page)).toEqual(NEW_VALUES);
});
