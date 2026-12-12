//! Tokens the server issues and later has to recognise: sync cursors, login
//! challenges and session tokens.
//!
//! All of them are authenticated with keys derived from one secret that lives
//! in the database. A cursor or challenge from another database, or from this
//! one before it was wiped, therefore fails to verify, which is what tells a
//! client to start over instead of silently skipping changes.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ed25519_dalek::SigningKey;
use hmac::{Hmac, Mac};
use rand::RngCore;
use sha2::{Digest, Sha256};
use sqlx::PgPool;
use subtle::ConstantTimeEq;

type HmacSha256 = Hmac<Sha256>;

const STOKEN_TAG_LEN: usize = 16;
const CHALLENGE_NAME_LEN: usize = 8;
const CHALLENGE_NONCE_LEN: usize = 16;
const CHALLENGE_TAG_LEN: usize = 32;
/// How long a client has to answer a login challenge.
const CHALLENGE_TTL_SECS: u64 = 300;
/// How far ahead of this server's clock a challenge may claim to be issued.
/// Covers ordinary skew; anything more is a clock that jumped backwards.
const CHALLENGE_SKEW_SECS: u64 = 60;
const ROOM_TICKET_BODY_LEN: usize = 48;
const GRANT_BODY_LEN: usize = 24;
const GRANT_TAG_LEN: usize = 32;
/// How long a user has to choose a new password once the recovery key has
/// been accepted.
const RECOVERY_GRANT_TTL_SECS: u64 = 600;
const ROOM_TICKET_TAG_LEN: usize = 32;
/// A room ticket only has to survive the trip from the app's backend to its
/// WebView and on to the server.
const ROOM_TICKET_TTL_SECS: u64 = 30;

pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes
}

pub fn to_base64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Clone)]
pub struct Keys {
    stoken: [u8; 32],
    challenge: [u8; 32],
    room_ticket: [u8; 32],
    recovery_grant: [u8; 32],
    name: [u8; 32],
}

/// What stands in for an account where a name has none, so that signing in
/// goes the same way for it, see `auth::verify_signed`. It is worked out from
/// the name and the server's secret, so asking again gets the same answer, as
/// it does for an account.
pub struct Decoy {
    /// Never an account's: those count up from one.
    pub id: i64,
    /// As long as what signup stores.
    pub salt: Vec<u8>,
    /// A key nobody holds.
    pub login_pubkey: [u8; 32],
}

/// Who may enter which room. Carried in a ticket, so the socket that
/// presents it needs no session token.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoomTicket {
    pub account_id: i64,
    /// The session that asked for the ticket. The room socket closes when
    /// that session ends.
    pub session_id: i64,
    pub collection_id: i64,
    pub item_id: i64,
    /// The collection's format when the ticket was issued. The room closes
    /// once it is another, see [`crate::format`].
    pub format: i64,
}

impl Keys {
    /// Load the server secret, creating it on first start.
    pub async fn load(pool: &PgPool) -> Result<Self, sqlx::Error> {
        let fresh = random_bytes::<32>();
        sqlx::query(
            "INSERT INTO server_meta (key, value) VALUES ('secret', $1) ON CONFLICT DO NOTHING",
        )
        .bind(&fresh[..])
        .execute(pool)
        .await?;
        let secret: Vec<u8> =
            sqlx::query_scalar("SELECT value FROM server_meta WHERE key = 'secret'")
                .fetch_one(pool)
                .await?;
        Ok(Self::from_secret(&secret))
    }

    pub fn from_secret(secret: &[u8]) -> Self {
        let derive = |label: &[u8]| -> [u8; 32] {
            let mut mac = HmacSha256::new_from_slice(secret).expect("any key length works");
            mac.update(label);
            mac.finalize().into_bytes().into()
        };
        Self {
            stoken: derive(b"mindstream-server/stoken/v1"),
            challenge: derive(b"mindstream-server/login-challenge/v1"),
            room_ticket: derive(b"mindstream-server/room-ticket/v1"),
            recovery_grant: derive(b"mindstream-server/recovery-grant/v1"),
            name: derive(b"mindstream-server/name/v1"),
        }
    }

    /// A value only this server can work out, for this name and purpose.
    fn of_name(&self, purpose: &[u8], name: &str) -> [u8; 32] {
        let mut mac = HmacSha256::new_from_slice(&self.name).expect("any key length works");
        mac.update(purpose);
        mac.update(&[0]);
        mac.update(name.as_bytes());
        mac.finalize().into_bytes().into()
    }

    pub fn decoy(&self, name: &str) -> Decoy {
        let id = self.of_name(b"id", name);
        let id = i64::from_be_bytes(id[..8].try_into().expect("8 bytes"));
        Decoy {
            id: id | i64::MIN,
            salt: self.of_name(b"salt", name).to_vec(),
            login_pubkey: SigningKey::from_bytes(&self.of_name(b"key", name))
                .verifying_key()
                .to_bytes(),
        }
    }

    /// A cursor: a change number the client hands back to ask for everything
    /// after it.
    pub fn stoken(&self, seq: i64) -> String {
        let seq = seq.to_be_bytes();
        let mut mac = HmacSha256::new_from_slice(&self.stoken).expect("any key length works");
        mac.update(&seq);
        let tag = mac.finalize().into_bytes();
        let mut token = [0u8; 8 + STOKEN_TAG_LEN];
        token[..8].copy_from_slice(&seq);
        token[8..].copy_from_slice(&tag[..STOKEN_TAG_LEN]);
        to_base64(&token)
    }

    pub fn parse_stoken(&self, token: &str) -> Option<i64> {
        let bytes = URL_SAFE_NO_PAD.decode(token).ok()?;
        if bytes.len() != 8 + STOKEN_TAG_LEN {
            return None;
        }
        let seq = i64::from_be_bytes(bytes[..8].try_into().ok()?);
        let expected = self.stoken(seq);
        bool::from(expected.as_bytes().ct_eq(token.as_bytes())).then_some(seq)
    }

    /// What a challenge says about the name it was issued for. A hash and
    /// not the account's number, which would tell a name that has one.
    fn challenge_name(&self, name: &str) -> [u8; CHALLENGE_NAME_LEN] {
        let tag = self.of_name(b"challenge", name);
        tag[..CHALLENGE_NAME_LEN]
            .try_into()
            .expect("the tag's length")
    }

    /// A login challenge: the name it was issued for, when, and a nonce,
    /// authenticated so the server need not remember it. It looks the same
    /// whether an account has the name or not.
    pub fn challenge(&self, name: &str) -> Vec<u8> {
        let mut out = Vec::with_capacity(16 + CHALLENGE_NONCE_LEN + CHALLENGE_TAG_LEN);
        out.extend_from_slice(&now_secs().to_be_bytes());
        out.extend_from_slice(&self.challenge_name(name));
        out.extend_from_slice(&random_bytes::<CHALLENGE_NONCE_LEN>());
        let mut mac = HmacSha256::new_from_slice(&self.challenge).expect("any key length works");
        mac.update(&out);
        out.extend_from_slice(&mac.finalize().into_bytes());
        out
    }

    pub fn verify_challenge(&self, challenge: &[u8], name: &str) -> ChallengeCheck {
        let body_len = 16 + CHALLENGE_NONCE_LEN;
        if challenge.len() != body_len + CHALLENGE_TAG_LEN {
            return ChallengeCheck::Invalid;
        }
        let (body, tag) = challenge.split_at(body_len);
        let mut mac = HmacSha256::new_from_slice(&self.challenge).expect("any key length works");
        mac.update(body);
        if mac.verify_slice(tag).is_err() {
            return ChallengeCheck::Invalid;
        }
        let issued = u64::from_be_bytes(body[..8].try_into().expect("8 bytes"));
        if body[8..16] != self.challenge_name(name) {
            return ChallengeCheck::Invalid;
        }
        let now = now_secs();
        // A challenge from the future stays valid past its forged timestamp,
        // since the age below saturates. Only a clock jumping backwards
        // mints one, but rejecting it is free.
        if issued > now.saturating_add(CHALLENGE_SKEW_SECS) {
            return ChallengeCheck::Expired;
        }
        if now.saturating_sub(issued) > CHALLENGE_TTL_SECS {
            return ChallengeCheck::Expired;
        }
        ChallengeCheck::Valid {
            nonce: body[16..].try_into().expect("the nonce's length"),
            expires: issued + CHALLENGE_TTL_SECS,
        }
    }
}

impl Keys {
    pub fn room_ticket(&self, ticket: RoomTicket) -> String {
        self.room_ticket_expiring(ticket, now_secs() + ROOM_TICKET_TTL_SECS)
    }

    /// The ticket's lifetime in seconds, for telling the client.
    pub const ROOM_TICKET_TTL_SECS: u64 = ROOM_TICKET_TTL_SECS;

    fn room_ticket_expiring(&self, ticket: RoomTicket, expires: u64) -> String {
        let mut out = Vec::with_capacity(ROOM_TICKET_BODY_LEN + ROOM_TICKET_TAG_LEN);
        out.extend_from_slice(&expires.to_be_bytes());
        out.extend_from_slice(&ticket.account_id.to_be_bytes());
        out.extend_from_slice(&ticket.session_id.to_be_bytes());
        out.extend_from_slice(&ticket.collection_id.to_be_bytes());
        out.extend_from_slice(&ticket.item_id.to_be_bytes());
        out.extend_from_slice(&ticket.format.to_be_bytes());
        let mut mac = HmacSha256::new_from_slice(&self.room_ticket).expect("any key length works");
        mac.update(&out);
        out.extend_from_slice(&mac.finalize().into_bytes());
        to_base64(&out)
    }

    /// The ticket's contents, if this server issued it and it has not
    /// expired. Whether the account is still a member is for the caller to
    /// check: a ticket says what was true when it was issued.
    pub fn verify_room_ticket(&self, token: &str) -> Option<RoomTicket> {
        let bytes = URL_SAFE_NO_PAD.decode(token).ok()?;
        if bytes.len() != ROOM_TICKET_BODY_LEN + ROOM_TICKET_TAG_LEN {
            return None;
        }
        let (body, tag) = bytes.split_at(ROOM_TICKET_BODY_LEN);
        let mut mac = HmacSha256::new_from_slice(&self.room_ticket).expect("any key length works");
        mac.update(body);
        mac.verify_slice(tag).ok()?;
        let field = |index: usize| -> [u8; 8] {
            body[index * 8..(index + 1) * 8]
                .try_into()
                .expect("8 bytes")
        };
        if u64::from_be_bytes(field(0)) < now_secs() {
            return None;
        }
        Some(RoomTicket {
            account_id: i64::from_be_bytes(field(1)),
            session_id: i64::from_be_bytes(field(2)),
            collection_id: i64::from_be_bytes(field(3)),
            item_id: i64::from_be_bytes(field(4)),
            format: i64::from_be_bytes(field(5)),
        })
    }

    /// Proof that an account's recovery key and second factor were just
    /// accepted, good for long enough to choose a new password. It names
    /// the second factor the account had, see `security::second_factor_id`,
    /// so a grant from before that changed is no good.
    pub fn recovery_grant(&self, account_id: i64, second_factor: i64) -> String {
        self.recovery_grant_expiring(
            account_id,
            second_factor,
            now_secs() + RECOVERY_GRANT_TTL_SECS,
        )
    }

    fn recovery_grant_expiring(&self, account_id: i64, second_factor: i64, expires: u64) -> String {
        let mut out = Vec::with_capacity(GRANT_BODY_LEN + GRANT_TAG_LEN);
        out.extend_from_slice(&expires.to_be_bytes());
        out.extend_from_slice(&account_id.to_be_bytes());
        out.extend_from_slice(&second_factor.to_be_bytes());
        let mut mac =
            HmacSha256::new_from_slice(&self.recovery_grant).expect("any key length works");
        mac.update(&out);
        out.extend_from_slice(&mac.finalize().into_bytes());
        to_base64(&out)
    }

    /// The account a recovery grant is for and the second factor it had, if
    /// the grant is ours and still valid.
    pub fn verify_recovery_grant(&self, token: &str) -> Option<(i64, i64)> {
        let bytes = URL_SAFE_NO_PAD.decode(token).ok()?;
        if bytes.len() != GRANT_BODY_LEN + GRANT_TAG_LEN {
            return None;
        }
        let (body, tag) = bytes.split_at(GRANT_BODY_LEN);
        let mut mac =
            HmacSha256::new_from_slice(&self.recovery_grant).expect("any key length works");
        mac.update(body);
        mac.verify_slice(tag).ok()?;
        if u64::from_be_bytes(body[..8].try_into().expect("8 bytes")) < now_secs() {
            return None;
        }
        let field = |index: usize| -> i64 {
            i64::from_be_bytes(
                body[index * 8..(index + 1) * 8]
                    .try_into()
                    .expect("8 bytes"),
            )
        };
        Some((field(1), field(2)))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ChallengeCheck {
    /// Ours, for this account and still in time. The nonce tells it apart
    /// from every other, until it expires.
    Valid {
        nonce: [u8; CHALLENGE_NONCE_LEN],
        expires: u64,
    },
    Expired,
    Invalid,
}

/// A fresh session token and the hash the server keeps of it.
pub fn new_session_token() -> (String, [u8; 32]) {
    let token = to_base64(&random_bytes::<32>());
    let hash = hash_session_token(&token);
    (token, hash)
}

pub fn hash_session_token(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stoken_round_trips_and_rejects_foreign_tokens() {
        let keys = Keys::from_secret(b"one");
        let token = keys.stoken(42);
        assert_eq!(keys.parse_stoken(&token), Some(42));
        assert_eq!(token.len(), 32);

        let other = Keys::from_secret(b"two");
        assert_eq!(other.parse_stoken(&token), None);
        assert_eq!(keys.parse_stoken("not-a-stoken"), None);
        // An etag has the alphabet of a stoken but not its length.
        assert_eq!(keys.parse_stoken("ukw7n0Fo0Snv0V-q5cSvHw"), None);
    }

    #[test]
    fn challenge_is_bound_to_the_name() {
        let keys = Keys::from_secret(b"one");
        let challenge = keys.challenge("seven");
        let ChallengeCheck::Valid { nonce, expires } = keys.verify_challenge(&challenge, "seven")
        else {
            panic!("a fresh challenge is not valid");
        };
        assert_eq!(nonce[..], challenge[16..32]);
        assert!(expires >= now_secs() + CHALLENGE_TTL_SECS - 1);
        assert_ne!(
            keys.verify_challenge(&keys.challenge("seven"), "seven"),
            ChallengeCheck::Valid { nonce, expires },
            "two challenges looked the same"
        );
        assert_eq!(
            keys.verify_challenge(&challenge, "eight"),
            ChallengeCheck::Invalid
        );

        let mut tampered = challenge.clone();
        tampered[20] ^= 1;
        assert_eq!(
            keys.verify_challenge(&tampered, "seven"),
            ChallengeCheck::Invalid
        );
        assert_eq!(
            Keys::from_secret(b"two").verify_challenge(&challenge, "seven"),
            ChallengeCheck::Invalid
        );
    }

    /// A decoy has to pass for an account to someone who asks twice, and be
    /// nobody's: not an account's number, and not a key anyone could hold.
    #[test]
    fn a_decoy_stays_the_same_and_belongs_to_nobody() {
        let keys = Keys::from_secret(b"one");
        let decoy = keys.decoy("nobody");
        let again = keys.decoy("nobody");
        assert_eq!(decoy.salt, again.salt);
        assert_eq!(decoy.login_pubkey, again.login_pubkey);
        assert_eq!(decoy.salt.len(), 32);
        assert!(decoy.id < 0 && again.id == decoy.id);
        assert!(ed25519_dalek::VerifyingKey::from_bytes(&decoy.login_pubkey).is_ok());

        let other = keys.decoy("somebody");
        assert_ne!(decoy.salt, other.salt);
        assert_ne!(decoy.login_pubkey, other.login_pubkey);
        assert_ne!(decoy.id, other.id);
        // Knowing the salt of one server says nothing about another's.
        assert_ne!(decoy.salt, Keys::from_secret(b"two").decoy("nobody").salt);
    }

    #[test]
    fn room_ticket_is_only_good_here_and_for_a_while() {
        let keys = Keys::from_secret(b"one");
        let ticket = RoomTicket {
            account_id: 3,
            session_id: 4,
            collection_id: 5,
            item_id: 8,
            format: 1,
        };
        let token = keys.room_ticket(ticket);
        assert_eq!(keys.verify_room_ticket(&token), Some(ticket));
        assert_eq!(Keys::from_secret(b"two").verify_room_ticket(&token), None);
        assert_eq!(keys.verify_room_ticket("garbage"), None);

        // Swapping the collection for another invalidates it.
        let mut bytes = URL_SAFE_NO_PAD.decode(&token).unwrap();
        bytes[31] ^= 1;
        assert_eq!(keys.verify_room_ticket(&to_base64(&bytes)), None);

        let expired = keys.room_ticket_expiring(ticket, now_secs() - 1);
        assert_eq!(keys.verify_room_ticket(&expired), None);
    }

    #[test]
    fn recovery_grant_names_its_account_and_expires() {
        let keys = Keys::from_secret(b"one");
        let grant = keys.recovery_grant(12, 7);
        assert_eq!(keys.verify_recovery_grant(&grant), Some((12, 7)));
        assert_eq!(
            Keys::from_secret(b"two").verify_recovery_grant(&grant),
            None
        );
        let expired = keys.recovery_grant_expiring(12, 7, now_secs() - 1);
        assert_eq!(keys.verify_recovery_grant(&expired), None);
        // A room ticket is not a grant, though the same server made both.
        let ticket = keys.room_ticket(RoomTicket {
            account_id: 12,
            session_id: 1,
            collection_id: 1,
            item_id: 1,
            format: 1,
        });
        assert_eq!(keys.verify_recovery_grant(&ticket), None);
    }

    #[test]
    fn stale_challenge_expires() {
        let keys = Keys::from_secret(b"one");
        let mut body = Vec::new();
        body.extend_from_slice(&(now_secs() - CHALLENGE_TTL_SECS - 5).to_be_bytes());
        body.extend_from_slice(&keys.challenge_name("seven"));
        body.extend_from_slice(&[0u8; CHALLENGE_NONCE_LEN]);
        let mut mac = HmacSha256::new_from_slice(&keys.challenge).unwrap();
        mac.update(&body);
        body.extend_from_slice(&mac.finalize().into_bytes());
        assert_eq!(
            keys.verify_challenge(&body, "seven"),
            ChallengeCheck::Expired
        );
    }
}
