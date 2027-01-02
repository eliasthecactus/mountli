//! Who is signed in, and how fast somebody may guess.

use std::{
    collections::HashMap,
    io,
    net::IpAddr,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::Serialize;

use crate::{random, same};

/// Somebody who did not come back for this long has to sign in again.
const UNUSED: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// Nobody has more devices. The one that was not used for the longest time has to go.
const MOST: usize = 100;
/// So many mistakes are free, because everybody mistypes.
const FREE: u32 = 3;
const LONGEST_WAIT: Duration = Duration::from_secs(60);
/// After this time, nobody is blamed for a mistake any more.
const FORGIVEN: Duration = Duration::from_secs(60 * 60);
/// Somebody with many addresses must not fill the memory.
const REMEMBERED: usize = 10_000;

struct Session {
    /// For the list. Opens nothing.
    id: String,
    token: String,
    name: String,
    since: SystemTime,
    last: SystemTime,
}

#[derive(Serialize)]
pub struct Shown {
    pub id: String,
    pub name: String,
    /// Both in seconds since 1970.
    pub since: u64,
    pub last: u64,
    /// The one that asks.
    pub this: bool,
}

/// They live as long as the server and its password. After that, everybody signs in again.
#[derive(Default)]
pub struct Sessions {
    all: Mutex<Vec<Session>>,
    password: Mutex<Option<SystemTime>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn seconds(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

impl Sessions {
    /// Whoever changes the password wants nobody inside who knew only the old one.
    pub fn only_since(&self, password: Option<SystemTime>) {
        let mut known = lock(&self.password);
        if *known != password {
            *known = password;
            lock(&self.all).clear();
        }
    }

    /// Answers with what the browser has to show from now on, or with nothing if the password of that time does not
    /// count any more.
    pub fn begin(&self, name: String, password: Option<SystemTime>) -> io::Result<Option<String>> {
        let (id, token, now) = (random()?, random()?, SystemTime::now());
        let known = lock(&self.password);
        if *known != password {
            return Ok(None);
        }
        let mut all = lock(&self.all);
        if all.len() >= MOST
            && let Some(oldest) = (0..all.len()).min_by_key(|at| all[*at].last)
        {
            all.remove(oldest);
        }
        all.push(Session { id, token: token.clone(), name, since: now, last: now });
        Ok(Some(token))
    }

    /// The number of the session, if there is one.
    pub fn find(&self, token: &str) -> Option<String> {
        let now = SystemTime::now();
        let mut all = lock(&self.all);
        all.retain(|session| now.duration_since(session.last).unwrap_or_default() < UNUSED);
        let found = all.iter_mut().find(|session| same(&session.token, token))?;
        found.last = now;
        Some(found.id.clone())
    }

    pub fn list(&self, this: &str) -> Vec<Shown> {
        let shown = |session: &Session| Shown {
            id: session.id.clone(),
            name: session.name.clone(),
            since: seconds(session.since),
            last: seconds(session.last),
            this: session.id == this,
        };
        let mut all: Vec<_> = lock(&self.all).iter().map(shown).collect();
        all.sort_by_key(|session| (!session.this, std::cmp::Reverse(session.last)));
        all
    }

    pub fn end(&self, id: &str) {
        lock(&self.all).retain(|session| session.id != id);
    }

    pub fn end_others(&self, id: &str) {
        lock(&self.all).retain(|session| session.id == id);
    }
}

/// Every wrong password makes the next attempt from the same address wait longer.
#[derive(Default)]
pub struct Tries(Mutex<HashMap<IpAddr, (u32, Instant)>>);

impl Tries {
    /// Counts an attempt as a mistake until it turns out to be right. Otherwise, a thousand at the same moment would all
    /// be the first one. The error says how long to wait.
    pub fn begin(&self, from: IpAddr) -> Result<(), Duration> {
        let mut all = lock(&self.0);
        all.retain(|_, (_, last)| last.elapsed() < FORGIVEN);
        if all.len() >= REMEMBERED
            && let Some(oldest) = all.iter().min_by_key(|(_, (_, last))| *last).map(|(address, _)| *address)
        {
            all.remove(&oldest);
        }
        let (mistakes, last) = all.entry(whole(from)).or_insert((0, Instant::now()));
        if let Some(more) = mistakes.checked_sub(FREE) {
            let pause = Duration::from_secs(1 << more.min(6)).min(LONGEST_WAIT);
            if let Some(rest) = pause.checked_sub(last.elapsed()).filter(|rest| !rest.is_zero()) {
                return Err(rest);
            }
        }
        *mistakes = mistakes.saturating_add(1);
        *last = Instant::now();
        Ok(())
    }

    pub fn right(&self, from: IpAddr) {
        lock(&self.0).remove(&whole(from));
    }
}

/// One customer of a provider has many networks of IPv6 addresses.
pub fn whole(address: IpAddr) -> IpAddr {
    match address.to_canonical() {
        IpAddr::V6(six) => IpAddr::V6((u128::from(six) >> 72 << 72).into()),
        four => four,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_ends_when_somebody_ends_it() {
        let sessions = Sessions::default();
        let begin = |name: &str| sessions.begin(name.to_owned(), None).unwrap().unwrap();
        let (one, two) = (begin("One"), begin("Two"));
        let (first, second) = (sessions.find(&one).unwrap(), sessions.find(&two).unwrap());
        assert!(first != one && first != second, "the list does not open anything");
        assert_eq!(sessions.find(&first), None);
        let list = sessions.list(&second);
        assert_eq!(
            list.iter().map(|session| (&*session.name, session.this)).collect::<Vec<_>>(),
            [("Two", true), ("One", false)]
        );
        sessions.end_others(&second);
        assert!(sessions.find(&one).is_none() && sessions.find(&two).is_some());
        sessions.end(&second);
        assert!(sessions.find(&two).is_none());
    }

    #[test]
    fn there_is_room_for_a_hundred_devices() {
        let sessions = Sessions::default();
        let tokens: Vec<_> = (0..MOST + 5).map(|_| sessions.begin(String::new(), None).unwrap().unwrap()).collect();
        assert_eq!(sessions.list("").len(), MOST);
        assert!(sessions.find(&tokens[0]).is_none() && sessions.find(&tokens[MOST]).is_some());
    }

    #[test]
    fn whoever_was_let_in_with_an_old_password_stays_outside() {
        let (sessions, old) = (Sessions::default(), SystemTime::now());
        sessions.only_since(Some(old));
        let inside = sessions.begin(String::new(), Some(old)).unwrap().unwrap();
        // The password changes while somebody is still being checked with the old one.
        sessions.only_since(Some(old + Duration::from_secs(1)));
        assert!(sessions.find(&inside).is_none());
        assert!(sessions.begin(String::new(), Some(old)).unwrap().is_none());
        assert!(sessions.list("").is_empty());
    }

    #[test]
    fn guessing_becomes_slow_for_the_one_who_guesses() {
        let tries = Tries::default();
        let address = |text: &str| text.parse::<IpAddr>().unwrap();
        for _ in 0..3 {
            assert_eq!(tries.begin(address("2001:db8::1")), Ok(()));
        }
        assert!(tries.begin(address("2001:db8::ffff")).is_err(), "the same network");
        assert!(tries.begin(address("2001:db8:0:ff::1")).is_err(), "the same customer");
        assert_eq!(tries.begin(address("2001:db8:0:100::1")), Ok(()));
        assert_eq!(tries.begin(address("192.0.2.1")), Ok(()));
        lock(&tries.0).insert(whole(address("2001:db8::1")), (40, Instant::now()));
        let wait = tries.begin(address("2001:db8::1")).unwrap_err();
        assert!(wait > Duration::from_secs(55) && wait <= LONGEST_WAIT, "{wait:?}");
        tries.right(address("2001:db8::1"));
        assert_eq!(tries.begin(address("2001:db8::1")), Ok(()));
    }
}
