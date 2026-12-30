const INFO = new TextEncoder().encode('mindstream-folio-room/v1');

/**
 * The key of a Folio note's live room, made from the note's room key. A
 * classic editor still open on a note converted elsewhere joins the same
 * room; with keys of their own, neither takes in the other's document.
 */
export async function folioRoomKey(noteKey: Uint8Array): Promise<Uint8Array> {
  const base = await crypto.subtle.importKey(
    'raw',
    noteKey.slice(),
    'HKDF',
    false,
    ['deriveBits']
  );
  const bits = await crypto.subtle.deriveBits(
    { name: 'HKDF', hash: 'SHA-256', salt: new Uint8Array(), info: INFO },
    base,
    256
  );
  return new Uint8Array(bits);
}
