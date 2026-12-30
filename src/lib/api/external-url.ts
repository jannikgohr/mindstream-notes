import { pushToast } from '$lib/components/toast.svelte';
import { tUiFormat } from '$lib/settings/i18n.svelte';
import { shortName } from '$lib/utils';
import { invokeTauri, isTauri, TauriCommandName } from './core';

/**
 * Open a link from note content outside the app. The native apps hand it to
 * the system, and `src-tauri/src/external_url.rs` holds the list of the links
 * they open: web, mail and phone links and those of some other apps. A
 * browser gets web, mail and phone links in a new tab. A toast names a link
 * that could not be opened, such as a phone link on a tablet.
 */
export async function openExternalUrl(url: string): Promise<void> {
  try {
    if (isTauri()) {
      await invokeTauri(TauriCommandName.OpenExternalUrl, { url });
    } else if (/^(https?:|mailto:|tel:)/i.test(url)) {
      window.open(url, '_blank', 'noopener,noreferrer');
    }
  } catch (err) {
    console.warn('[openExternalUrl] failed to open link', url, err);
    pushToast(
      tUiFormat('editor.link.openFailed', { address: shortName(url) }),
      {
        variant: 'error'
      }
    );
  }
}
