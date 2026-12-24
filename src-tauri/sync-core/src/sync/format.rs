//! The format of each space, and what a sync does when it is not this app's.
//!
//! Every space (the vault, each shared folder) has one format on the server:
//! the shape its items take. It rises only for changes an older app cannot
//! read, and only the space's owner raises it, which for the vault is any
//! device of the account. This app reads and writes [`SPACE_FORMAT`], and the
//! server refuses its item writes into a space at any other format.
//!
//! - A space at a newer format is paused: not pulled, not pushed. Its local
//!   edits wait and go up once the app is updated. The other spaces sync.
//! - A space at an older format is upgraded and raised when this account
//!   owns it. A member's app cannot raise it, so it pulls the space and
//!   holds its own changes back until the owner's app has.
//!
//! Either way the user is told, see [`FormatHold`].

use etebase::error::Error as EtebaseError;
use etebase::{Account, Collection};
use serde::Serialize;

use crate::db::Db;
use crate::error::{from_server, AppError, AppResult};

/// The format of the spaces this app reads and writes.
///
/// 2: every app honours a note's version (`note_schema`) and leaves a note
/// of a version it does not know as it is. 0.5.0 and 0.5.1 do not, and would
/// write over such a note, so they have to stay out of a space that holds
/// one. Items keep the shape of format 1.
pub const SPACE_FORMAT: u32 = 2;

/// The oldest format this app still reads and upgrades.
const OLDEST_FORMAT: u32 = 1;

/// One step per format from [`OLDEST_FORMAT`] on: `UPGRADES[i]` takes what
/// this device holds of a space from `OLDEST_FORMAT + i` to the next, for
/// instance by marking the rows the new format writes differently, so that
/// the push after the raise rewrites them. The mark needs a column of its
/// own that the push reads next to `rev > pushed_rev` and the pull does not.
/// Raising `rev` would make the row unsent, and the pull between the step
/// and the push would then keep the local name and place over newer ones.
///
/// Steps run only where the space is raised. The other devices pull what
/// that one rewrites, and what they push is in the new shape anyway. Until
/// the raise, the pull reads the space's items in their old shape.
type Upgrade = fn(&Db, Option<&str>) -> AppResult<()>;
const UPGRADES: [Upgrade; (SPACE_FORMAT - OLDEST_FORMAT) as usize] = [same_shape];

/// 1 to 2: nothing this device holds changes shape.
fn same_shape(_: &Db, _: Option<&str>) -> AppResult<()> {
    Ok(())
}

/// How a sync treats one space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Standing {
    /// At this app's format: pulled and pushed.
    Current,
    /// At a newer format than this app's: left alone until the app is
    /// updated.
    AppTooOld,
    /// At an older format that only its owner can raise: pulled, and this
    /// device's changes wait.
    WaitingForOwner,
}

const APP_TOO_OLD: &str = "app_too_old";

/// A space this sync did not push to because of its format.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FormatHold {
    /// `app_too_old` or `waiting_for_owner`.
    pub reason: &'static str,
    /// The shared folder's root. `None` for the vault.
    pub folder_id: Option<String>,
    pub folder_name: Option<String>,
    /// The folder's owner when that is someone else.
    pub owner: Option<String>,
}

impl FormatHold {
    pub(super) fn new(db: &Db, standing: Standing, root_folder_id: Option<&str>) -> Option<Self> {
        let reason = match standing {
            Standing::Current => return None,
            Standing::AppTooOld => APP_TOO_OLD,
            Standing::WaitingForOwner => "waiting_for_owner",
        };
        let (folder_name, owner) = match root_folder_id {
            None => (None, None),
            Some(root) => super::limits::folder_and_owner(db, root).unwrap_or_else(|err| {
                log::warn!("[sync] could not read shared folder {root}: {err}");
                (None, None)
            }),
        };
        Some(Self {
            reason,
            folder_id: root_folder_id.map(str::to_string),
            folder_name,
            owner,
        })
    }

    /// Whether the space was not even pulled.
    pub(super) fn app_too_old(&self) -> bool {
        self.reason == APP_TOO_OLD
    }
}

/// Where a space stands before anything is raised. A collection this device
/// just created has no format yet; the server made it at this app's.
pub(super) fn standing(format: Option<u32>) -> Standing {
    match format {
        None => Standing::Current,
        Some(format) if format > SPACE_FORMAT => Standing::AppTooOld,
        Some(format) if format == SPACE_FORMAT => Standing::Current,
        Some(_) => Standing::WaitingForOwner,
    }
}

/// Where `collection` stands for this sync, after upgrading and raising it
/// if it is older and this account may raise it. `scope` is the shared
/// folder's collection uid, `None` for the vault. Without `self_username`
/// the server says whether the account is the owner.
#[maybe_async::maybe_async]
pub(super) async fn settle(
    db: &Db,
    account: &Account,
    collection: &Collection,
    scope: Option<&str>,
    self_username: Option<&str>,
) -> AppResult<Standing> {
    let format = collection.format();
    if standing(format) != Standing::WaitingForOwner {
        return Ok(standing(format));
    }
    let owner = collection.owner().filter(|_| scope.is_some());
    if let (Some(owner), Some(me)) = (owner, self_username) {
        if !owner.eq_ignore_ascii_case(me) {
            return Ok(Standing::WaitingForOwner);
        }
    }
    let from = format.unwrap_or(SPACE_FORMAT);
    if from < OLDEST_FORMAT {
        return Err(AppError::InvalidArg(format!(
            "space {} is at format {from}, older than this app reads",
            collection.uid()
        )));
    }
    // Before the raise: once it is raised, only rows in the new shape may go
    // up. A step only marks rows, so running it again changes nothing.
    for step in &UPGRADES[(from - OLDEST_FORMAT) as usize..] {
        #[cfg(test)]
        super::tests::upgrading();
        step(db, scope)?;
    }
    match account.mindstream().raise_format(collection.uid()).await {
        Ok(()) => {}
        // Not the owner's to raise. The owner's app does it once updated.
        Err(EtebaseError::PermissionDenied(_)) => return Ok(Standing::WaitingForOwner),
        // Raised past this app meanwhile by a newer one.
        Err(EtebaseError::Refused { status: 426, .. }) => return Ok(Standing::AppTooOld),
        Err(err) => {
            return Err(from_server(
                format_args!("raise the format of {}", collection.uid()),
                err,
            ))
        }
    }
    log::info!(
        "[sync] raised space {} from format {from} to {SPACE_FORMAT}",
        collection.uid()
    );
    Ok(Standing::Current)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::open_memory_for_tests;

    #[test]
    fn a_space_stands_by_its_format_against_the_apps() {
        assert_eq!(standing(Some(SPACE_FORMAT)), Standing::Current);
        assert_eq!(standing(None), Standing::Current);
        assert_eq!(standing(Some(SPACE_FORMAT + 1)), Standing::AppTooOld);
        assert_eq!(standing(Some(SPACE_FORMAT - 1)), Standing::WaitingForOwner);
    }

    #[test]
    fn the_window_is_told_which_space_waits_and_why() {
        let db = open_memory_for_tests();
        assert_eq!(FormatHold::new(&db, Standing::Current, None), None);
        let vault = FormatHold::new(&db, Standing::AppTooOld, None).unwrap();
        assert_eq!(
            serde_json::to_value(vault).unwrap(),
            serde_json::json!({
                "reason": "app_too_old",
                "folder_id": null,
                "folder_name": null,
                "owner": null,
            })
        );
        let folder = FormatHold::new(&db, Standing::WaitingForOwner, Some("root")).unwrap();
        assert_eq!(folder.reason, "waiting_for_owner");
        assert_eq!(folder.folder_id.as_deref(), Some("root"));
    }
}
