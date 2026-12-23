/**
 * Stands in for an embed's iframe when the embed policy keeps it from
 * loading (see ./embed-policy). Excalidraw renders it inside the embed's
 * frame, so it moves and scales like the iframe would.
 *
 * That frame takes no pointer input until a first click activates the embed.
 * The buttons take theirs at once (app.css), while the pointer selects: a
 * drawing tool has to be able to go over them.
 */

import { openExternalUrl } from '$lib/api/external-url';
import { tUi, tUiFormat } from '$lib/settings/i18n.svelte';
import { embedHost, youtubeEmbed, type EmbedDecision } from './embed-policy';

const MESSAGE_KEYS = {
  blocked: 'freeform.embed.blocked',
  unsupported: 'freeform.embed.unsupported',
  'not-https': 'freeform.embed.notHttps'
} as const;

export interface EmbedPlaceholderProps {
  link: string;
  decision: Exclude<EmbedDecision, 'load'>;
  /** The canvas's pointer selects rather than draws. */
  clickable: boolean;
  onAllowHost: (host: string) => void;
}

/**
 * The video's thumbnail in place of a player that can't play here, with
 * the way out to the browser. Playlists have no single thumbnail.
 */
function YoutubeCard({
  link,
  clickable
}: Pick<EmbedPlaceholderProps, 'link' | 'clickable'>) {
  const videoId = youtubeEmbed(link)?.videoId;
  return (
    <div className="freeform-embed-youtube" data-clickable={clickable}>
      {videoId && (
        <img
          className="freeform-embed-youtube__thumbnail"
          src={`https://i.ytimg.com/vi/${videoId}/hqdefault.jpg`}
          alt=""
          draggable={false}
        />
      )}
      <div className="freeform-embed-youtube__panel">
        <p>{tUi('freeform.embed.youtubeUnavailable')}</p>
        <button
          type="button"
          className="freeform-embed-placeholder__button freeform-embed-placeholder__button--primary"
          onClick={() => void openExternalUrl(link)}
        >
          {tUi('freeform.embed.watchOnYoutube')}
        </button>
      </div>
    </div>
  );
}

export default function EmbedPlaceholder({
  link,
  decision,
  clickable,
  onAllowHost
}: EmbedPlaceholderProps) {
  if (decision === 'youtube-card') {
    return <YoutubeCard link={link} clickable={clickable} />;
  }
  const host = embedHost(link);
  return (
    <div className="freeform-embed-placeholder" data-clickable={clickable}>
      {host && <p className="freeform-embed-placeholder__host">{host}</p>}
      <p>{tUi(MESSAGE_KEYS[decision])}</p>
      {host && (
        <div className="freeform-embed-placeholder__actions">
          {decision === 'blocked' && (
            <button
              type="button"
              className="freeform-embed-placeholder__button freeform-embed-placeholder__button--primary"
              onClick={() => onAllowHost(host)}
            >
              {tUiFormat('freeform.embed.allow', { host })}
            </button>
          )}
          <button
            type="button"
            className="freeform-embed-placeholder__button"
            onClick={() => void openExternalUrl(link)}
          >
            {tUi('freeform.embed.openInBrowser')}
          </button>
        </div>
      )}
    </div>
  );
}
