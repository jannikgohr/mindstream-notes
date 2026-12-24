use rusqlite::Connection;

use super::*;

const P: &str = "com.example.recognizer";

fn vault() -> Connection {
    let mut conn = Connection::open_in_memory().unwrap();
    crate::migrations::run(&mut conn).unwrap();
    conn
}

fn job(key: &str, payload: &str) -> NewJob {
    NewJob {
        dedupe_key: key.into(),
        payload: payload.into(),
        prepare: "prepare".into(),
        continuation: "done".into(),
        note_id: Some("note".into()),
        page_id: Some(key.into()),
    }
}

fn queue_one(conn: &mut Connection, key: &str, payload: &str, now: i64) -> bool {
    queue(conn, P, &[job(key, payload)], now).unwrap()
}

#[test]
fn queuing_a_waiting_key_replaces_it_but_not_the_running_job() {
    let mut conn = vault();
    assert!(queue_one(&mut conn, "a", "first", 1));
    assert!(queue_one(&mut conn, "a", "second", 2));
    assert_eq!(counts(&conn, P).unwrap().queued, 1);

    let running = claim(&conn, P, 3).unwrap().unwrap();
    assert_eq!(running.payload, "second");
    assert!(queue_one(&mut conn, "a", "third", 4));
    assert_eq!(
        counts(&conn, P).unwrap(),
        Counts {
            queued: 1,
            running: 1,
            failed: 0
        }
    );
}

#[test]
fn queuing_a_key_again_forgets_its_failure() {
    let mut conn = vault();
    for key in ["a", "b"] {
        queue_one(&mut conn, key, "", 1);
        let failed = claim(&conn, P, 1).unwrap().unwrap();
        fail(&conn, failed.id, key, 1).unwrap();
    }
    queue(&mut conn, "other", &[job("b", "")], 2).unwrap();
    assert_eq!(counts(&conn, P).unwrap().failed, 2);

    assert!(queue_one(&mut conn, "a", "", 2));
    let left = failures(&conn, P).unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].error, "b");

    // Queued again while it runs, so its failure is already out of date.
    let running = claim(&conn, P, 2).unwrap().unwrap();
    queue_one(&mut conn, "a", "", 3);
    fail(&conn, running.id, "a", 3).unwrap();
    assert_eq!(failures(&conn, P).unwrap(), left);
    assert_eq!(counts(&conn, P).unwrap().queued, 1);
}

#[test]
fn one_job_runs_at_a_time_per_plugin() {
    let mut conn = vault();
    queue_one(&mut conn, "a", "", 1);
    queue_one(&mut conn, "b", "", 1);
    queue(&mut conn, "other", &[job("a", "")], 1).unwrap();

    let first = claim(&conn, P, 1).unwrap().unwrap();
    assert_eq!(first.dedupe_key, "a");
    assert_eq!(claim(&conn, P, 1).unwrap(), None);
    assert_eq!(ready_plugins(&conn, 1).unwrap(), vec!["other".to_string()]);

    finish(&conn, first.id).unwrap();
    assert_eq!(claim(&conn, P, 1).unwrap().unwrap().dedupe_key, "b");
}

#[test]
fn retryable_failures_wait_one_five_and_thirty_minutes_then_give_up() {
    let mut conn = vault();
    queue_one(&mut conn, "a", "", 1);
    let mut now = 1;
    for delay in RETRY_DELAYS_MS {
        let job = claim(&conn, P, now).unwrap().unwrap();
        assert!(retry_later(&conn, job.id, now).unwrap());
        assert_eq!(claim(&conn, P, now + delay - 1).unwrap(), None);
        now += delay;
    }
    let job = claim(&conn, P, now).unwrap().unwrap();
    assert_eq!(job.attempts, 3);
    assert!(!retry_later(&conn, job.id, now).unwrap());
}

#[test]
fn a_job_queued_during_a_retry_wait_replaces_the_retry() {
    let mut conn = vault();
    queue_one(&mut conn, "a", "old", 1);
    let job = claim(&conn, P, 1).unwrap().unwrap();
    queue_one(&mut conn, "a", "new", 2);
    assert!(retry_later(&conn, job.id, 2).unwrap());
    let next = claim(&conn, P, 2).unwrap().unwrap();
    assert_eq!((next.payload.as_str(), next.attempts), ("new", 0));
}

#[test]
fn limits_count_failures_and_refuse_the_whole_batch() {
    let mut conn = vault();
    let big = "x".repeat(MAX_PAYLOAD_BYTES);
    let fill = (MAX_QUEUED_BYTES as usize / MAX_PAYLOAD_BYTES) as i64;
    let batch: Vec<_> = (0..fill).map(|i| job(&i.to_string(), &big)).collect();
    assert!(queue(&mut conn, P, &batch, 1).unwrap());

    // A failed job still counts.
    let failed = claim(&conn, P, 1).unwrap().unwrap();
    fail(&conn, failed.id, "boom", 1).unwrap();
    assert!(!queue(&mut conn, P, &[job("new", "y"), job("new2", "")], 1).unwrap());
    assert_eq!(counts(&conn, P).unwrap().queued as i64, fill - 1);
    // Replacing a waiting job in place still fits.
    assert!(queue_one(&mut conn, "1", &big, 1));

    let mut conn = vault();
    let batch: Vec<_> = (0..=MAX_JOBS).map(|i| job(&i.to_string(), "")).collect();
    assert!(!queue(&mut conn, P, &batch, 1).unwrap());
    assert_eq!(counts(&conn, P).unwrap(), Counts::default());
}

#[test]
fn oversized_payloads_are_refused() {
    let mut conn = vault();
    let err = queue(
        &mut conn,
        P,
        &[job("a", &"x".repeat(MAX_PAYLOAD_BYTES + 1))],
        1,
    );
    assert!(err.is_err());
}

#[test]
fn only_the_newest_failures_are_kept() {
    let mut conn = vault();
    let batch: Vec<_> = (0..KEPT_FAILURES + 5)
        .map(|i| job(&i.to_string(), ""))
        .collect();
    queue(&mut conn, P, &batch, 1).unwrap();
    for now in 0..KEPT_FAILURES + 5 {
        let job = claim(&conn, P, now + 1).unwrap().unwrap();
        fail(&conn, job.id, &format!("error {now}"), now + 1).unwrap();
    }
    let kept = failures(&conn, P).unwrap();
    assert_eq!(kept.len() as i64, KEPT_FAILURES);
    assert_eq!(kept[0].error, format!("error {}", KEPT_FAILURES + 4));
    assert_eq!(kept.last().unwrap().error, "error 5");
}

#[test]
fn retry_dismiss_and_cancel_all() {
    let mut conn = vault();
    queue_one(&mut conn, "a", "", 1);
    let job = claim(&conn, P, 1).unwrap().unwrap();
    fail(&conn, job.id, "boom", 1).unwrap();
    retry(&conn, P, job.id, 2).unwrap();
    assert_eq!(counts(&conn, P).unwrap().queued, 1);

    let job = claim(&conn, P, 2).unwrap().unwrap();
    fail(&conn, job.id, "boom", 2).unwrap();
    // Queued again meanwhile, so there is no failure left to retry.
    queue_one(&mut conn, "a", "", 3);
    retry(&conn, P, job.id, 3).unwrap();
    assert_eq!(
        counts(&conn, P).unwrap(),
        Counts {
            queued: 1,
            running: 0,
            failed: 0
        }
    );

    let running = claim(&conn, P, 3).unwrap().unwrap();
    queue_one(&mut conn, "b", "", 3);
    queue_one(&mut conn, "c", "", 3);
    cancel_all(&conn, P).unwrap();
    assert!(!is_running(&conn, running.id).unwrap());
    // A cancelled job's late outcome changes nothing.
    fail(&conn, running.id, "late", 4).unwrap();
    assert!(retry_later(&conn, running.id, 4).unwrap());
    assert_eq!(counts(&conn, P).unwrap(), Counts::default());

    queue_one(&mut conn, "d", "", 5);
    let job = claim(&conn, P, 5).unwrap().unwrap();
    fail(&conn, job.id, "boom", 5).unwrap();
    dismiss(&conn, P, job.id).unwrap();
    assert_eq!(counts(&conn, P).unwrap(), Counts::default());
}

#[test]
fn recovery_requeues_running_jobs_unless_their_key_is_waiting() {
    let mut conn = vault();
    queue_one(&mut conn, "a", "", 1);
    queue_one(&mut conn, "b", "", 1);
    claim(&conn, P, 1).unwrap().unwrap();
    queue_one(&mut conn, "a", "newer", 2);
    recover(&conn).unwrap();
    assert_eq!(
        counts(&conn, P).unwrap(),
        Counts {
            queued: 2,
            running: 0,
            failed: 0
        }
    );

    let mut conn = vault();
    queue_one(&mut conn, "a", "", 1);
    claim(&conn, P, 1).unwrap().unwrap();
    recover(&conn).unwrap();
    assert_eq!(claim(&conn, P, 1).unwrap().unwrap().dedupe_key, "a");
}

#[test]
fn forget_drops_every_job_of_the_plugin_only() {
    let mut conn = vault();
    queue_one(&mut conn, "a", "", 1);
    queue(&mut conn, "other", &[job("a", "")], 1).unwrap();
    forget(&conn, P).unwrap();
    assert_eq!(counts(&conn, P).unwrap(), Counts::default());
    assert_eq!(counts(&conn, "other").unwrap().queued, 1);
}

#[test]
fn a_released_job_runs_again_without_using_a_retry() {
    let mut conn = vault();
    queue_one(&mut conn, "a", "", 1);
    let job = claim(&conn, P, 1).unwrap().unwrap();
    release(&conn, job.id).unwrap();
    assert_eq!(claim(&conn, P, 1).unwrap().unwrap().attempts, 0);
}
