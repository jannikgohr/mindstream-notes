//! Plugin background jobs: the queue rules both hosts share.
//!
//! Only the loops that call plugins and send requests exist once per host.
//! Every function takes the current time, so the rules do not depend on a
//! clock. A job's payload is plugin data; requests, responses and secrets are
//! never stored.

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};

pub mod request;

pub const MAX_PAYLOAD_BYTES: usize = 16 * 1024;
pub const MAX_CONTEXT_BYTES: usize = 64 * 1024;
pub const MAX_JOBS: i64 = 10_000;
pub const MAX_QUEUED_BYTES: i64 = 16 * 1024 * 1024;
pub const KEPT_FAILURES: i64 = 100;
/// After the first, second and third retryable failure.
pub const RETRY_DELAYS_MS: [i64; 3] = [60_000, 5 * 60_000, 30 * 60_000];
pub const QUEUE_FULL: &str = "queue-full";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewJob {
    pub dedupe_key: String,
    pub payload: String,
    pub prepare: String,
    pub continuation: String,
    /// The ink page the job reads and writes, if any.
    pub note_id: Option<String>,
    pub page_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub id: i64,
    pub plugin_id: String,
    pub dedupe_key: String,
    pub payload: String,
    pub prepare: String,
    pub continuation: String,
    pub note_id: Option<String>,
    pub page_id: Option<String>,
    /// Retries already used.
    pub attempts: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub queued: u32,
    pub running: u32,
    pub failed: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub id: i64,
    pub error: String,
    pub note_id: Option<String>,
    pub page_id: Option<String>,
    pub failed_at: i64,
}

/// Refuses a job the host must not queue, whatever the queue holds.
pub fn validate(job: &NewJob) -> AppResult<()> {
    if job.payload.len() > MAX_PAYLOAD_BYTES {
        return Err(AppError::InvalidArg(format!(
            "job payload is {} bytes, more than the {MAX_PAYLOAD_BYTES} allowed",
            job.payload.len()
        )));
    }
    if job.dedupe_key.is_empty() || job.dedupe_key.len() > 512 {
        return Err(AppError::InvalidArg(
            "job dedupe key must be 1 to 512 bytes".into(),
        ));
    }
    if job.prepare.is_empty() || job.continuation.is_empty() {
        return Err(AppError::InvalidArg(
            "job needs a prepare and a continuation export".into(),
        ));
    }
    if job.page_id.is_some() && job.note_id.is_none() {
        return Err(AppError::InvalidArg("a job's page needs its note".into()));
    }
    Ok(())
}

/// Queues `jobs` together, replacing waiting jobs with the same dedupe key.
/// Returns false, queuing none of them, when the plugin's queue would pass a
/// limit; failed jobs count towards it.
pub fn queue(conn: &mut Connection, plugin_id: &str, jobs: &[NewJob], now: i64) -> AppResult<bool> {
    for job in jobs {
        validate(job)?;
    }
    let tx = conn.transaction()?;
    for job in jobs {
        tx.execute(
            "DELETE FROM plugin_jobs WHERE plugin_id = ?1 AND dedupe_key = ?2 AND state = 'queued'",
            params![plugin_id, job.dedupe_key],
        )?;
        tx.execute(
            "INSERT INTO plugin_jobs(plugin_id, dedupe_key, payload, prepare, continuation,
                                     note_id, page_id, state, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, 'queued', ?8)",
            params![
                plugin_id,
                job.dedupe_key,
                job.payload,
                job.prepare,
                job.continuation,
                job.note_id,
                job.page_id,
                now
            ],
        )?;
    }
    let (count, bytes): (i64, i64) = tx.query_row(
        "SELECT COUNT(*), COALESCE(SUM(LENGTH(CAST(payload AS BLOB))), 0)
         FROM plugin_jobs WHERE plugin_id = ?1",
        params![plugin_id],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    if count > MAX_JOBS || bytes > MAX_QUEUED_BYTES {
        return Ok(false);
    }
    tx.commit()?;
    Ok(true)
}

/// Plugins with a job ready to run and none running.
pub fn ready_plugins(conn: &Connection, now: i64) -> AppResult<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT plugin_id FROM plugin_jobs q
         WHERE state = 'queued' AND not_before <= ?1
           AND NOT EXISTS (SELECT 1 FROM plugin_jobs r
                           WHERE r.plugin_id = q.plugin_id AND r.state = 'running')
         ORDER BY plugin_id",
    )?;
    let rows = stmt.query_map(params![now], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Marks the plugin's oldest ready job running and returns it. None while
/// one of its jobs is running: one job runs at a time per plugin.
pub fn claim(conn: &Connection, plugin_id: &str, now: i64) -> AppResult<Option<Job>> {
    let job = conn
        .query_row(
            "SELECT id, plugin_id, dedupe_key, payload, prepare, continuation, note_id, page_id, attempts
             FROM plugin_jobs q
             WHERE plugin_id = ?1 AND state = 'queued' AND not_before <= ?2
               AND NOT EXISTS (SELECT 1 FROM plugin_jobs r
                               WHERE r.plugin_id = ?1 AND r.state = 'running')
             ORDER BY not_before, id LIMIT 1",
            params![plugin_id, now],
            |row| {
                Ok(Job {
                    id: row.get(0)?,
                    plugin_id: row.get(1)?,
                    dedupe_key: row.get(2)?,
                    payload: row.get(3)?,
                    prepare: row.get(4)?,
                    continuation: row.get(5)?,
                    note_id: row.get(6)?,
                    page_id: row.get(7)?,
                    attempts: row.get(8)?,
                })
            },
        )
        .optional()?;
    if let Some(job) = &job {
        conn.execute(
            "UPDATE plugin_jobs SET state = 'running', updated_at = ?2 WHERE id = ?1",
            params![job.id, now],
        )?;
    }
    Ok(job)
}

/// Whether the job is still running: not cancelled or forgotten meanwhile.
/// A host checks before calling the continuation and applying its effects.
pub fn is_running(conn: &Connection, id: i64) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM plugin_jobs WHERE id = ?1 AND state = 'running')",
        params![id],
        |row| row.get(0),
    )?)
}

/// The job's continuation returned, or `prepare` asked for no request.
pub fn finish(conn: &Connection, id: i64) -> AppResult<()> {
    conn.execute(
        "DELETE FROM plugin_jobs WHERE id = ?1 AND state = 'running'",
        params![id],
    )?;
    Ok(())
}

/// Fails the job with `error`, keeping only the plugin's newest failures.
pub fn fail(conn: &Connection, id: i64, error: &str, now: i64) -> AppResult<()> {
    let error: String = error.chars().take(2000).collect();
    let plugin: Option<String> = conn
        .query_row(
            "UPDATE plugin_jobs SET state = 'failed', error = ?2, updated_at = ?3
             WHERE id = ?1 AND state = 'running' RETURNING plugin_id",
            params![id, error, now],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(plugin) = plugin {
        conn.execute(
            "DELETE FROM plugin_jobs WHERE plugin_id = ?1 AND state = 'failed' AND id NOT IN (
                SELECT id FROM plugin_jobs WHERE plugin_id = ?1 AND state = 'failed'
                ORDER BY updated_at DESC, id DESC LIMIT ?2)",
            params![plugin, KEPT_FAILURES],
        )?;
    }
    Ok(())
}

/// Puts a job whose request hit a retryable failure back in the queue after
/// the next delay. Returns false when its retries are used up, so the host
/// hands the failure to the continuation. A job queued meanwhile under the
/// same key replaces the retry.
// TODO: keep the request's error on the retrying job and show it in
// Background work. Until the retries run out (about 36 minutes), an
// unreachable server shows only as a waiting job, and no toast fires.
pub fn retry_later(conn: &Connection, id: i64, now: i64) -> AppResult<bool> {
    let row: Option<(String, String, u32)> = conn
        .query_row(
            "SELECT plugin_id, dedupe_key, attempts FROM plugin_jobs WHERE id = ?1 AND state = 'running'",
            params![id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    let Some((plugin, key, attempts)) = row else {
        // Cancelled meanwhile: nothing to retry or report.
        return Ok(true);
    };
    let Some(delay) = RETRY_DELAYS_MS.get(attempts as usize) else {
        return Ok(false);
    };
    if waiting(conn, &plugin, &key)? {
        finish(conn, id)?;
    } else {
        conn.execute(
            "UPDATE plugin_jobs SET state = 'queued', attempts = attempts + 1,
                    not_before = ?2, updated_at = ?3 WHERE id = ?1",
            params![id, now + delay, now],
        )?;
    }
    Ok(true)
}

fn waiting(conn: &Connection, plugin_id: &str, key: &str) -> AppResult<bool> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM plugin_jobs WHERE plugin_id = ?1 AND dedupe_key = ?2 AND state = 'queued')",
        params![plugin_id, key],
        |row| row.get(0),
    )?)
}

/// Puts a running job back without using a retry, when its plugin stopped
/// being runnable mid-job, for example while it awaits approval.
pub fn release(conn: &Connection, id: i64) -> AppResult<()> {
    let row: Option<(String, String)> = conn
        .query_row(
            "SELECT plugin_id, dedupe_key FROM plugin_jobs WHERE id = ?1 AND state = 'running'",
            params![id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    if let Some((plugin, key)) = row {
        if waiting(conn, &plugin, &key)? {
            finish(conn, id)?;
        } else {
            conn.execute(
                "UPDATE plugin_jobs SET state = 'queued' WHERE id = ?1",
                params![id],
            )?;
        }
    }
    Ok(())
}

/// Jobs left running when the app quit or the vault closed run again.
pub fn recover(conn: &Connection) -> AppResult<()> {
    conn.execute(
        "DELETE FROM plugin_jobs WHERE state = 'running' AND EXISTS (
            SELECT 1 FROM plugin_jobs q WHERE q.plugin_id = plugin_jobs.plugin_id
              AND q.dedupe_key = plugin_jobs.dedupe_key AND q.state = 'queued')",
        [],
    )?;
    conn.execute(
        "UPDATE plugin_jobs SET state = 'queued' WHERE state = 'running'",
        [],
    )?;
    Ok(())
}

pub fn counts(conn: &Connection, plugin_id: &str) -> AppResult<Counts> {
    let mut stmt = conn
        .prepare("SELECT state, COUNT(*) FROM plugin_jobs WHERE plugin_id = ?1 GROUP BY state")?;
    let mut counts = Counts::default();
    for row in stmt.query_map(params![plugin_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, u32>(1)?))
    })? {
        let (state, n) = row?;
        match state.as_str() {
            "queued" => counts.queued = n,
            "running" => counts.running = n,
            _ => counts.failed = n,
        }
    }
    Ok(counts)
}

/// The plugin's failed jobs, newest first.
pub fn failures(conn: &Connection, plugin_id: &str) -> AppResult<Vec<Failure>> {
    let mut stmt = conn.prepare(
        "SELECT id, COALESCE(error, ''), note_id, page_id, updated_at FROM plugin_jobs
         WHERE plugin_id = ?1 AND state = 'failed' ORDER BY updated_at DESC, id DESC",
    )?;
    let rows = stmt.query_map(params![plugin_id], |row| {
        Ok(Failure {
            id: row.get(0)?,
            error: row.get(1)?,
            note_id: row.get(2)?,
            page_id: row.get(3)?,
            failed_at: row.get(4)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Queues a failed job again with fresh retries, unless one with its key is
/// already waiting, which makes it redundant.
pub fn retry(conn: &Connection, plugin_id: &str, id: i64, now: i64) -> AppResult<()> {
    let key: Option<String> = conn
        .query_row(
            "SELECT dedupe_key FROM plugin_jobs WHERE id = ?1 AND plugin_id = ?2 AND state = 'failed'",
            params![id, plugin_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(key) = key else { return Ok(()) };
    if waiting(conn, plugin_id, &key)? {
        dismiss(conn, plugin_id, id)
    } else {
        conn.execute(
            "UPDATE plugin_jobs SET state = 'queued', attempts = 0, not_before = 0,
                    error = NULL, updated_at = ?2 WHERE id = ?1",
            params![id, now],
        )?;
        Ok(())
    }
}

pub fn dismiss(conn: &Connection, plugin_id: &str, id: i64) -> AppResult<()> {
    conn.execute(
        "DELETE FROM plugin_jobs WHERE id = ?1 AND plugin_id = ?2 AND state = 'failed'",
        params![id, plugin_id],
    )?;
    Ok(())
}

/// Drops the plugin's queued and running jobs. The host aborts the request
/// in flight; its result is no longer applied. Failures stay until dismissed.
pub fn cancel_all(conn: &Connection, plugin_id: &str) -> AppResult<()> {
    conn.execute(
        "DELETE FROM plugin_jobs WHERE plugin_id = ?1 AND state IN ('queued', 'running')",
        params![plugin_id],
    )?;
    Ok(())
}

/// Drops every job of a plugin that was disabled or removed.
pub fn forget(conn: &Connection, plugin_id: &str) -> AppResult<()> {
    conn.execute(
        "DELETE FROM plugin_jobs WHERE plugin_id = ?1",
        params![plugin_id],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
