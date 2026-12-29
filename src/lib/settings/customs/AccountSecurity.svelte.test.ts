import {
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor
} from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const status = vi.fn();
const sessions = vi.fn();
const changePassword = vi.fn();
const auth = vi.hoisted(() => ({
  session: null as { username: string; server_url: string } | null
}));

vi.mock('$lib/api/auth.svelte', () => ({
  authSession: {
    get current() {
      return auth.session;
    }
  }
}));

vi.mock('$lib/api/account', () => ({
  accountSecurityStatus: () => status(),
  accountSessions: () => sessions(),
  accountChangePassword: (current: string, password: string, code?: string) =>
    changePassword(current, password, code),
  accountBeginAuthenticator: vi.fn(),
  accountConfirmAuthenticator: vi.fn(),
  accountEndOtherSessions: vi.fn(),
  accountEndSession: vi.fn(),
  accountNewBackupCodes: vi.fn(),
  accountNewRecoveryKey: vi.fn(),
  accountRemoveAuthenticator: vi.fn()
}));

vi.mock('$lib/api/sharing', () => ({
  ownKeyFingerprint: async () => '45680   71497'
}));

vi.mock('../store.svelte', () => ({ settingsDialog: { open: true } }));

import AccountSecurity from './AccountSecurity.svelte';

const OVERVIEW = {
  authenticator: false,
  backupCodes: 0,
  recoveryKey: true,
  sessionVerified: false
};

beforeEach(() => {
  auth.session = { username: 'ann', server_url: 'https://notes.example.test/' };
  status.mockReset();
  sessions.mockReset();
  sessions.mockResolvedValue([]);
  changePassword.mockReset();
});

afterEach(cleanup);

async function fillPasswordForm(current: string) {
  await fireEvent.click(
    screen.getByRole('button', { name: 'Change password' })
  );
  await fireEvent.input(screen.getByLabelText('Current password'), {
    target: { value: current }
  });
  await fireEvent.input(screen.getByLabelText('New password'), {
    target: { value: 'a new password' }
  });
  await fireEvent.input(screen.getByLabelText('Repeat password'), {
    target: { value: 'a new password' }
  });
  const submit = screen
    .getAllByRole('button', { name: 'Change password' })
    .find((el) => el.getAttribute('type') === 'submit');
  await fireEvent.click(submit as HTMLElement);
}

describe('AccountSecurity', () => {
  it('asks nothing of the server while signed out', () => {
    auth.session = null;
    render(AccountSecurity);
    expect(screen.getByText(/Sign in to manage/)).toBeTruthy();
    expect(status).not.toHaveBeenCalled();
  });

  it('shows what the account has set up', async () => {
    status.mockResolvedValueOnce(OVERVIEW);
    render(AccountSecurity);

    expect(
      (await screen.findByTestId('two-factor-status')).textContent
    ).toMatch(/Off/);
    expect(screen.getByTestId('recovery-key-status').textContent).toMatch(
      /has a recovery key/
    );
    expect(screen.getByTestId('account-devices')).toBeTruthy();
  });

  it('warns when the account has no recovery key', async () => {
    status.mockResolvedValueOnce({ ...OVERVIEW, recoveryKey: false });
    render(AccountSecurity);
    expect(
      (await screen.findByTestId('recovery-key-status')).textContent
    ).toMatch(/no way back in/);
  });

  it('says why it could not load and tries again when asked', async () => {
    status
      .mockRejectedValueOnce({
        code: 'refused',
        message: 'no',
        reason: 'unreachable'
      })
      .mockResolvedValueOnce(OVERVIEW);
    render(AccountSecurity);

    expect(await screen.findByText(/reach the server/)).toBeTruthy();
    await fireEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByTestId('two-factor-status')).toBeTruthy();
  });

  it('reads everything again after the password changed', async () => {
    status.mockResolvedValue(OVERVIEW);
    changePassword.mockResolvedValueOnce(undefined);
    render(AccountSecurity);
    await screen.findByTestId('account-password');
    await waitFor(() => expect(sessions).toHaveBeenCalledTimes(1));

    await fillPasswordForm('the old password');

    await waitFor(() =>
      expect(changePassword).toHaveBeenCalledWith(
        'the old password',
        'a new password',
        ''
      )
    );
    expect(
      await screen.findByText(/Every other device was signed out/)
    ).toBeTruthy();
    // The other devices are gone from the server, so the list is asked for
    // again, and so is the overview.
    await waitFor(() => expect(sessions).toHaveBeenCalledTimes(2));
    expect(status).toHaveBeenCalledTimes(2);
  });

  it('says a wrong current password next to its field and keeps the form', async () => {
    status.mockResolvedValue(OVERVIEW);
    changePassword.mockRejectedValueOnce({
      code: 'refused',
      message: 'no',
      reason: 'login_bad_signature'
    });
    render(AccountSecurity);
    await screen.findByTestId('account-password');
    await fillPasswordForm('not the password');

    const field = screen.getByLabelText('Current password');
    await waitFor(() =>
      expect(field.getAttribute('aria-invalid')).toBe('true')
    );
    expect(field.closest('label')?.textContent).toMatch(/Wrong password/);
    expect(field.closest('label')?.textContent).toMatch(
      /use your recovery key/
    );
    expect(screen.queryByText(/Every other device was signed out/)).toBeNull();

    await fireEvent.input(field, { target: { value: 'the password' } });
    expect(field.getAttribute('aria-invalid')).toBe('false');
    expect(screen.queryByText(/Wrong password/)).toBeNull();
  });

  it('checks the new password when its field is left and when the form is sent', async () => {
    status.mockResolvedValue(OVERVIEW);
    render(AccountSecurity);
    await screen.findByTestId('account-password');
    await fillPasswordForm('hunter22');
    await waitFor(() => expect(changePassword).toHaveBeenCalledOnce());
    changePassword.mockClear();
    await fireEvent.click(
      await screen.findByRole('button', { name: 'Change password' })
    );

    await fireEvent.input(screen.getByLabelText('New password'), {
      target: { value: 'short' }
    });
    const tooShort = () => screen.queryByText('Use at least 8 characters.');
    expect(tooShort()).toBeNull();
    await fireEvent.blur(screen.getByLabelText('New password'));
    expect(tooShort()).toBeTruthy();
  });

  it('points to the recovery key only where the account has one', async () => {
    status.mockResolvedValueOnce({ ...OVERVIEW, recoveryKey: false });
    render(AccountSecurity);
    await screen.findByTestId('account-password');
    await fireEvent.click(
      screen.getByRole('button', { name: 'Change password' })
    );
    expect(screen.queryByText(/use your recovery key/)).toBeNull();
    cleanup();

    status.mockResolvedValueOnce(OVERVIEW);
    render(AccountSecurity);
    await screen.findByTestId('account-password');
    await fireEvent.click(
      screen.getByRole('button', { name: 'Change password' })
    );
    expect(screen.getByText(/use your recovery key/)).toBeTruthy();
  });
});
