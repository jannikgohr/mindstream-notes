import { expect, it } from 'vitest';
import { OpenElsewhereError, vaultFailureText } from './open-elsewhere';

it('shows a refusal as its own sentence and wraps any other failure', () => {
  const refusal =
    '“Work” is open in another tab. Switch to that tab to use it.';
  expect(
    vaultFailureText(
      new OpenElsewhereError(refusal),
      'vault.open.failed.message'
    )
  ).toBe(refusal);
  expect(
    vaultFailureText(new Error('disk full'), 'vault.open.failed.message')
  ).toBe(
    'Opening the vault failed: disk full. Your current vault remains open.'
  );
});
