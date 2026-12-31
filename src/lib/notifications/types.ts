import type { Component } from 'svelte';
import type { UserKey } from '$lib/api/sharing';
import type { Problem } from '$lib/error-details';

export type NotificationKind =
  | 'update'
  | 'share-invite'
  | 'generic'
  | 'account'
  | 'sync-offline'
  | 'sync-failed'
  | 'session-ended'
  | 'save-failed'
  | 'sync-limit'
  | 'sync-format'
  | 'sync-protocol'
  | 'sync-quarantine'
  | 'folder-lost'
  | 'plugin-gated'
  | 'plugin-new';
export type NotificationWidgetType = 'update' | 'share-invite' | 'generic';

export interface AppNotification<TData = unknown> {
  id: string;
  kind: NotificationKind;
  widgetType: NotificationWidgetType;
  createdAt: number;
  data: TData;
  onOpen?: () => void | Promise<void>;
  /** The label of the button that runs `onOpen`. Without one the whole card
   *  is the button. */
  action?: string;
  /** `onOpen` tries again. The list stays open to show how that went. */
  retry?: boolean;
  /** `onOpen` leads to the account page, which lists the notice itself. */
  opensAccount?: boolean;
  /** The shared folder it is about, which the file list marks. */
  folderId?: string;
  /** The error it tells of. Adds a button that copies the details. */
  problem?: Omit<Problem, 'message'>;
  /** Asks before what the notice holds is given up. Without one the notice
   *  is only hidden. */
  onDismiss?: () => void | Promise<void>;
  /** The user dismissed it. Set only through `dismissNotification`. */
  dismissed?: boolean;
  /**
   * For a notice that stands for a list, a key for each thing on it. A
   * dismissed notice comes back when a report names a key the one before
   * did not.
   */
  entries?: readonly string[];
}

export interface UpdateNotificationData {
  version: string;
  currentVersion: string;
  manual: boolean;
  breaking: boolean;
}

/** An invitation to a shared folder that waits for an answer. */
export interface ShareInviteNotificationData {
  invitationId: string;
  collectionUid: string;
  // The folder's name, which comes with the invitation. Null only when the
  // server did not send it along.
  name: string | null;
  senderUsername: string | null;
  accessLevel: 'read_only' | 'read_write' | 'admin';
  // The sender's key, held against the one this device remembers for them.
  // Null when the invitation names no sender.
  senderKey: UserKey | null;
}

export interface NotificationWidgetProps {
  notification: AppNotification;
  onClose?: () => void;
}

export type NotificationWidgetComponent = Component<NotificationWidgetProps>;
