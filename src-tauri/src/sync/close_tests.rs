//! A close of the vault ends a sync that waits for the server.

use std::io::{BufRead, BufReader};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use etebase::utils::randombytes;

use super::protocol_check_tests::{answer, signed_up_at, Info, Seen};
use super::scheduler::SyncScheduler;
use super::*;
use crate::db::open_memory_for_tests;
use crate::vault_jobs::{Job, Jobs};

/// The next request, once it is here. It is not answered.
async fn next_request(listener: &Arc<TcpListener>) -> TcpStream {
    let listener = listener.clone();
    tokio::task::spawn_blocking(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut line = String::new();
        BufReader::new(&stream).read_line(&mut line).unwrap();
        assert!(line.starts_with("GET "), "{line}");
        stream
    })
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_close_ends_a_sync_the_server_holds_and_cancelled_it_runs_again() {
    let listener = Arc::new(TcpListener::bind("127.0.0.1:0").unwrap());
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let key = randombytes(32);
    let blob = {
        let (listener, url, key) = (listener.clone(), url.clone(), key.clone());
        tokio::task::spawn_blocking(move || {
            let signup = std::thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                answer(stream, 0, Info::HangUp, &Seen::default());
            });
            let blob = signed_up_at(&url).save(Some(&key)).unwrap();
            signup.join().unwrap();
            blob
        })
        .await
        .unwrap()
    };

    let ended = Arc::new(Mutex::new(Vec::new()));
    let jobs = Arc::new(Jobs::default());
    let scheduler = Arc::new(SyncScheduler::new());
    let syncing = {
        let (jobs, scheduler, ended) = (jobs.clone(), scheduler.clone(), ended.clone());
        let sync = move |job: Job, stop: Stop| {
            let (url, blob, key) = (url.clone(), blob.clone(), key.clone());
            let ended = ended.clone();
            async move {
                let blocking_job = job.clone();
                let result = tokio::task::spawn_blocking(move || {
                    let _job = blocking_job;
                    let client = etebase::Client::new("close-test", &url).unwrap();
                    let account = Account::restore(client, &blob, Some(&key))
                        .unwrap()
                        .stopped_by(&stop);
                    let info = auth::SessionInfo {
                        username: "ann".into(),
                        server_url: url,
                    };
                    let db = open_memory_for_tests();
                    check_and_run(&db, &account, &info, None, &|_| {})
                });
                let Err(RunError::Unreachable(why)) = result.await.unwrap() else {
                    panic!("the server answered nothing");
                };
                ended.lock().unwrap().push(why);
                drop(job);
            }
        };
        tokio::spawn(async move { scheduler.run_alone(&jobs, sync).await })
    };

    let held = next_request(&listener).await;
    let pause = jobs.pause().unwrap();
    let pause = tokio::task::spawn_blocking(move || {
        pause.wait(Duration::from_secs(60)).unwrap();
        pause
    })
    .await
    .unwrap();
    // Not by its timeout, which would drain the jobs too, only later.
    assert_eq!(ended.lock().unwrap().len(), 1);
    assert!(ended.lock().unwrap()[0].contains("the request was stopped"));
    // What waits for the sync to be out of the way waits for its request, and
    // not for the close as well.
    let mut out_of_the_way = std::pin::pin!(scheduler.acquire_in_flight());
    for _ in 0..20 {
        assert!(futures_util::poll!(&mut out_of_the_way).is_pending());
        tokio::task::spawn_blocking(|| {}).await.unwrap();
    }
    drop(held);
    drop(out_of_the_way.await);

    drop(pause);
    drop(next_request(&listener).await);
    syncing.await.unwrap().unwrap();
    assert_eq!(ended.lock().unwrap().len(), 2);
}
