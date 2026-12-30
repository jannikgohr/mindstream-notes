import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
import { MIN_PASSWORD_LENGTH } from './styles';

/** What is wrong with a field. Said when the field is left or the form is
 *  sent, not while it is filled in, and gone once it is put right. */
export function checkedField(problem: () => string | null) {
  let told = $state(false);
  $effect(() => {
    if (problem() === null) told = false;
  });
  return {
    get shown() {
      return told ? problem() : null;
    },
    tell() {
      told = problem() !== null;
    }
  };
}

/** Leaving a field for a button says nothing yet: the new line would move the
 *  button away from under the press. A submit button says it itself. */
export function leftForButton(event: FocusEvent): boolean {
  return event.relatedTarget instanceof HTMLButtonElement;
}

/** The checks on a new password and its repeat. */
export function newPasswordCheck(password: () => string, again: () => string) {
  const long = () => password().length >= MIN_PASSWORD_LENGTH;
  const tooShort = checkedField(() =>
    password().length === 0 || long()
      ? null
      : tUiFormat('account.password.tooShort', { count: MIN_PASSWORD_LENGTH })
  );
  const mismatch = checkedField(() =>
    long() && again().length > 0 && password() !== again()
      ? tUi('account.password.mismatch')
      : null
  );
  function tell() {
    tooShort.tell();
    mismatch.tell();
  }
  return {
    get tooShort() {
      return tooShort.shown;
    },
    get mismatch() {
      return mismatch.shown;
    },
    get filled() {
      return password().length > 0 && again().length > 0;
    },
    get good() {
      return long() && password() === again();
    },
    tell,
    left(event: FocusEvent) {
      if (!leftForButton(event)) tell();
    }
  };
}
