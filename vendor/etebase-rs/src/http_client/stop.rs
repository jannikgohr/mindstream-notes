use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread,
};

use crate::error::{Error, Result};

/// Ends the requests of an account from another thread. The one under way
/// and every later one fail as if the connection were lost.
///
/// See [`Account::stopped_by`](crate::Account::stopped_by).
#[derive(Clone, Default)]
pub struct Stop(Arc<Shared>);

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    stopped: bool,
    /// Requests under way, the ones nobody waits for any more included.
    running: usize,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Wait for a change and take the lock again.
    fn change<'a>(&self, state: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        self.changed.wait(state).unwrap_or_else(|e| e.into_inner())
    }
}

impl Stop {
    pub fn stop(&self) {
        self.0.state().stopped = true;
        self.0.changed.notify_all();
    }

    pub fn is_stopped(&self) -> bool {
        self.0.state().stopped
    }

    /// Wait until no request is under way. One that was stopped can still
    /// reach the server until then.
    pub fn wait_for_requests(&self) {
        let mut state = self.0.state();
        while state.running > 0 {
            state = self.0.change(state);
        }
    }

    /// `request`, or an error once stopped. A blocking request cannot be
    /// ended from outside, so it runs on a thread of its own, which is left
    /// to its timeout. The server may still act on it, as on any request
    /// whose answer got lost.
    pub(super) fn or_answer<T: Send + 'static>(
        &self,
        request: impl FnOnce() -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let lost = || Error::Connection("the request was stopped".to_string());
        let mut state = self.0.state();
        if state.stopped {
            return Err(lost());
        }
        let answer = Arc::new(Mutex::new(None));
        let (given, shared) = (answer.clone(), self.0.clone());
        thread::Builder::new()
            .name("etebase-request".to_string())
            .spawn(move || {
                let result = catch_unwind(AssertUnwindSafe(request))
                    .unwrap_or_else(|_| Err(Error::Generic("the request panicked".to_string())));
                *given.lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
                shared.state().running -= 1;
                shared.changed.notify_all();
            })
            .map_err(|e| Error::Generic(e.to_string()))?;
        state.running += 1;
        loop {
            if let Some(answer) = answer.lock().unwrap_or_else(|e| e.into_inner()).take() {
                return answer;
            }
            if state.stopped {
                return Err(lost());
            }
            state = self.0.change(state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn a_request_answers_until_it_is_stopped() {
        let stop = Stop::default();
        assert_eq!(stop.or_answer(|| Ok(7)), Ok(7));
        stop.wait_for_requests();

        // One that hangs until the test ends.
        let (release, held) = mpsc::channel::<()>();
        let (started, starts) = mpsc::channel();
        let ended = {
            let stop = stop.clone();
            thread::spawn(move || {
                stop.or_answer(move || {
                    started.send(()).unwrap();
                    let _ = held.recv();
                    Ok(())
                })
            })
        };
        starts.recv().unwrap();
        stop.stop();
        assert!(matches!(ended.join().unwrap(), Err(Error::Connection(_))));

        let later = stop.or_answer(|| -> Result<()> { panic!("must not be sent") });
        assert!(matches!(later, Err(Error::Connection(_))));

        // It is under way until it ends by itself.
        assert_eq!(stop.0.state().running, 1);
        drop(release);
        stop.wait_for_requests();
    }

    #[test]
    fn a_request_that_panics_does_not_hang() {
        let answer = Stop::default().or_answer(|| -> Result<()> { panic!("on purpose") });
        assert!(matches!(answer, Err(Error::Generic(_))));
    }
}
