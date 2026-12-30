import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';
import PickerSelect from './PickerSelect.svelte';

afterEach(cleanup);

describe('PickerSelect', () => {
  it('tells an empty list from a search that matches nothing', async () => {
    const props = {
      value: '',
      items: [] as { value: string; label: string }[],
      unsetLabel: 'None',
      searchLabel: 'Search choices',
      noItemsLabel: 'No folders yet',
      ariaLabel: 'Folder',
      onChange: vi.fn()
    };
    const { rerender } = render(PickerSelect, props);
    await fireEvent.click(screen.getByRole('button', { name: 'Folder' }));
    expect(screen.getByText('No folders yet')).toBeTruthy();

    await rerender({ ...props, items: [{ value: 'a', label: 'Archive' }] });
    await fireEvent.input(
      screen.getByRole('textbox', { name: 'Search choices' }),
      { target: { value: 'proj' } }
    );
    expect(screen.getByText('Nothing matches “proj”.')).toBeTruthy();
    expect(screen.queryByText('No folders yet')).toBeNull();
  });

  it('filters options and selects a result', async () => {
    const onChange = vi.fn();
    render(PickerSelect, {
      value: '',
      items: [
        { value: 'a', label: 'Archive' },
        { value: 'p', label: 'Projects' }
      ],
      unsetLabel: 'None',
      searchLabel: 'Search choices',
      noItemsLabel: 'No folders yet',
      ariaLabel: 'Folder',
      onChange
    });

    await fireEvent.click(screen.getByRole('button', { name: 'Folder' }));
    const search = screen.getByRole('textbox', { name: 'Search choices' });
    await fireEvent.input(search, { target: { value: 'proj' } });

    expect(screen.queryByText('Archive')).toBeNull();
    await fireEvent.click(screen.getByRole('option', { name: 'Projects' }));
    expect(onChange).toHaveBeenCalledWith('p');
  });
});
