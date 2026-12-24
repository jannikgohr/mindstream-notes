import { cleanup, fireEvent, render } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

vi.mock('./store.svelte', () => ({
  getSettingValue: vi.fn(() => 'self-hosted'),
  isModified: vi.fn(() => true),
  isPending: vi.fn(() => false),
  setSettingValue: vi.fn(() => Promise.resolve()),
  resetSettingValue: vi.fn(() => Promise.resolve())
}));
vi.mock('$lib/api/auth.svelte', () => ({ authSession: { current: null } }));
vi.mock('./registry.svelte', () => ({
  CUSTOM_COMPONENT_LOADERS: {},
  INFO_VALUES: {},
  SETTING_ACTIONS: {}
}));
// bits-ui's select does not compile in this test environment, and the
// rows under test are radio buttons that never render it.
vi.mock('./SettingSelect.svelte', () => ({ default: () => {} }));
vi.mock('./pickers.svelte', () => ({
  folderOptions: () => [],
  tagOptions: () => []
}));
vi.mock('./i18n.svelte', () => ({
  tLabel: (_ns: string, id: string) => id,
  tDescription: () => '',
  tUi: (key: string) => key,
  tValue: (_id: string, value: string) => value
}));

import SettingControl from './SettingControl.svelte';
import { resetSettingValue, setSettingValue } from './store.svelte';
import type { Setting } from './types';

const serverType = {
  id: 'account.serverType',
  scope: 'V',
  type: 'radio',
  default: 'local-only',
  options: ['managed', 'self-hosted', 'local-only']
} as Setting;

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe('SettingControl', () => {
  it('offers to reset a changed setting', () => {
    const { queryByRole, queryByLabelText } = render(SettingControl, {
      setting: serverType
    });
    expect(queryByRole('button', { name: 'reset' })).not.toBeNull();
    expect(queryByLabelText('modified')).not.toBeNull();
  });

  it('shows no modified marker or reset for a setting without a default to return to', () => {
    const { queryByRole, queryByLabelText } = render(SettingControl, {
      setting: { ...serverType, resettable: false }
    });
    expect(queryByRole('button', { name: 'reset' })).toBeNull();
    expect(queryByLabelText('modified')).toBeNull();
  });
});

it.each([true, false])(
  'opens a setting’s help, compact: %s',
  async (compact) => {
    const help = vi.fn();
    const { getByRole } = render(SettingControl, {
      setting: { ...serverType, help },
      compact
    });
    await fireEvent.click(getByRole('button', { name: 'help' }));
    expect(help).toHaveBeenCalledOnce();
  }
);

describe('SettingControl secret', () => {
  const apiKey = {
    id: 'plugins.example.api-key',
    scope: 'D',
    type: 'secret'
  } as Setting;

  it('shows what is typed without saving it, and saves when focus leaves', async () => {
    const { getByLabelText, getByRole } = render(SettingControl, {
      setting: apiKey
    });
    const field = getByLabelText('plugins.example.api-key') as HTMLInputElement;
    const eye = getByRole('button', { name: 'settings.secret.show' });

    await fireEvent.click(eye);
    expect(field.type).toBe('text');

    field.focus();
    await fireEvent.input(field, { target: { value: 'sk-1' } });
    expect(await fireEvent.mouseDown(eye)).toBe(false);
    eye.focus();
    await fireEvent.click(eye);
    expect(field.type).toBe('password');
    expect(field.value).toBe('sk-1');
    expect(setSettingValue).not.toHaveBeenCalled();

    await fireEvent.click(eye);
    expect(field.type).toBe('text');
    eye.blur();
    await tick();
    expect(setSettingValue).toHaveBeenCalledWith(apiKey.id, 'sk-1');
    expect(field.value).toBe('');
    expect(field.type).toBe('password');
  });

  it('saves on Enter', async () => {
    const { getByLabelText } = render(SettingControl, { setting: apiKey });
    const field = getByLabelText('plugins.example.api-key') as HTMLInputElement;
    await fireEvent.input(field, { target: { value: 'sk-2' } });
    await fireEvent.keyDown(field, { key: 'Enter' });
    expect(setSettingValue).toHaveBeenCalledWith(apiKey.id, 'sk-2');
  });

  it('saves what was typed when the settings close', async () => {
    const { getByLabelText, unmount } = render(SettingControl, {
      setting: apiKey
    });
    await fireEvent.input(getByLabelText('plugins.example.api-key'), {
      target: { value: 'sk-3' }
    });
    unmount();
    expect(setSettingValue).toHaveBeenCalledWith(apiKey.id, 'sk-3');
  });
});

describe('SettingControl text', () => {
  const endpoint = {
    id: 'plugins.example.endpoint',
    scope: 'D',
    type: 'text',
    warning: (value: unknown) => `bad ${String(value)}`
  } as Setting;

  it('checks what is typed without saving it, and saves when focus leaves', async () => {
    const { getByRole } = render(SettingControl, { setting: endpoint });
    const field = getByRole('textbox') as HTMLInputElement;
    expect(getByRole('status').textContent).toBe('bad self-hosted');

    field.focus();
    await fireEvent.input(field, { target: { value: 'http://a' } });
    expect(field.value).toBe('http://a');
    expect(getByRole('status').textContent).toBe('bad http://a');
    expect(setSettingValue).not.toHaveBeenCalled();

    field.blur();
    expect(vi.mocked(setSettingValue).mock.calls).toEqual([
      [endpoint.id, 'http://a']
    ]);
  });

  // A browser reports Enter in a text field as a change.
  it('saves on Enter', async () => {
    const { getByRole } = render(SettingControl, { setting: endpoint });
    const field = getByRole('textbox') as HTMLInputElement;
    await fireEvent.input(field, { target: { value: 'http://b' } });
    await fireEvent.change(field);
    expect(vi.mocked(setSettingValue).mock.calls).toEqual([
      [endpoint.id, 'http://b']
    ]);
  });

  it('saves what was typed when the settings close', async () => {
    const { getByRole, unmount } = render(SettingControl, {
      setting: endpoint
    });
    await fireEvent.input(getByRole('textbox'), {
      target: { value: 'http://c' }
    });
    unmount();
    expect(vi.mocked(setSettingValue).mock.calls).toEqual([
      [endpoint.id, 'http://c']
    ]);
  });

  it('saves nothing when the text is back to what it was', async () => {
    const { getByRole } = render(SettingControl, { setting: endpoint });
    const field = getByRole('textbox') as HTMLInputElement;
    field.focus();
    await fireEvent.input(field, { target: { value: 'self-hosted2' } });
    await fireEvent.input(field, { target: { value: 'self-hosted' } });
    field.blur();
    expect(setSettingValue).not.toHaveBeenCalled();
  });

  it('drops what was typed on reset', async () => {
    const { getByRole, unmount } = render(SettingControl, {
      setting: endpoint
    });
    await fireEvent.input(getByRole('textbox'), {
      target: { value: 'http://d' }
    });
    const reset = getByRole('button', { name: 'reset' });
    expect(await fireEvent.mouseDown(reset)).toBe(false);
    await fireEvent.click(reset);
    unmount();
    expect(resetSettingValue).toHaveBeenCalledWith(endpoint.id);
    expect(setSettingValue).not.toHaveBeenCalled();
  });

  it('saves while typing beside the view it changes', async () => {
    const { getByRole } = render(SettingControl, {
      setting: endpoint,
      live: true
    });
    await fireEvent.input(getByRole('textbox'), { target: { value: 'tag' } });
    expect(setSettingValue).toHaveBeenCalledWith(endpoint.id, 'tag');
  });
});
