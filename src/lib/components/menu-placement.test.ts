import { describe, expect, it } from 'vitest';
import { placeMenu, placeSubmenu } from './menu-placement';

const phone = { width: 360, height: 640 };
const desktop = { width: 1280, height: 800 };

describe('placeMenu', () => {
  it('opens at the pointer when the menu fits', () => {
    expect(
      placeMenu(
        { x: 100, y: 100 },
        { width: 200, height: 300 },
        desktop,
        'below'
      )
    ).toEqual({ left: 100, top: 100 });
  });

  it('moves a menu back inside the right and bottom edges', () => {
    expect(
      placeMenu(
        { x: 1200, y: 700 },
        { width: 200, height: 300 },
        desktop,
        'below'
      )
    ).toEqual({ left: 1072, top: 492 });
  });

  it('keeps a menu as tall as the window at the top inset', () => {
    // The menu caps at the window height minus both insets and scrolls.
    expect(
      placeMenu({ x: 20, y: 500 }, { width: 200, height: 624 }, phone, 'below')
    ).toEqual({ left: 20, top: 8 });
  });

  it('treats the anchor as the bottom edge when placed above', () => {
    expect(
      placeMenu({ x: 20, y: 600 }, { width: 200, height: 100 }, phone, 'above')
    ).toEqual({ left: 20, top: 500 });
  });
});

describe('placeSubmenu', () => {
  const row = { top: 100, left: 100, right: 300 };

  it('opens to the right when it fits', () => {
    expect(placeSubmenu(row, { width: 200, height: 100 }, desktop)).toEqual({
      left: 304,
      top: 95,
      opensLeft: false
    });
  });

  it('opens to the left when the right side is too narrow for its measured width', () => {
    const wide = { top: 100, left: 700, right: 900 };
    expect(placeSubmenu(wide, { width: 400, height: 100 }, desktop)).toEqual({
      left: 296,
      top: 95,
      opensLeft: true
    });
  });

  it('expands in place when a wide label fits on neither side', () => {
    const phoneRow = { top: 100, left: 80, right: 280 };
    expect(placeSubmenu(phoneRow, { width: 240, height: 100 }, phone)).toBe(
      'inline'
    );
  });

  it('moves up from a low row and stays inside the window', () => {
    const low = { top: 750, left: 100, right: 300 };
    expect(
      placeSubmenu(low, { width: 200, height: 300 }, desktop)
    ).toMatchObject({
      top: 492
    });
  });
});
