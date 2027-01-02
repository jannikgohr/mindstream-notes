/**
 * The tokens other programs use the local API with. Mirror of
 * src-tauri/src/local_api.rs. Desktop only.
 */

import { invokeTauri, TauriCommandName } from './core';

export type ApiPermission = 'read' | 'write' | 'trash';

/** Times are milliseconds since the Unix epoch. */
export interface ApiToken {
  id: string;
  name: string;
  /** With the names the folders had when the token was made. `null` is the
   *  whole vault. */
  folders: { id: string; name: string }[] | null;
  permissions: ApiPermission[];
  created: number;
  expires: number | null;
  last_used: number | null;
}

export interface NewApiToken {
  name: string;
  folders: string[] | null;
  permissions: ApiPermission[];
  expires: number | null;
}

export function listApiTokens(): Promise<ApiToken[]> {
  return invokeTauri(TauriCommandName.ListApiTokens);
}

export interface MadeApiToken {
  token: ApiToken;
  /** The token itself. Nothing keeps it. */
  secret: string;
  /** Where an AI agent uses it. */
  mcp_url: string;
  /** Address and token as most agent programs keep a server. */
  mcp_entry: object;
}

export function createApiToken(input: NewApiToken): Promise<MadeApiToken> {
  return invokeTauri(TauriCommandName.CreateApiToken, { ...input });
}

export function revokeApiToken(id: string): Promise<void> {
  return invokeTauri(TauriCommandName.RevokeApiToken, { id });
}

/** Whether the API of this app answers on `port`. */
export function localApiAnswers(port: number): Promise<boolean> {
  return invokeTauri(TauriCommandName.LocalApiAnswers, { port });
}
