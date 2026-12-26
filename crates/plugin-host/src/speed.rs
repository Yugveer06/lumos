//! Measures how fast the connection to a website is.

use crate::http::WebRequest;
use crate::permissions::Permissions;
use std::ops::Range;
use std::str::FromStr;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Ping,
    Download,
    Upload,
}

impl FromStr for Kind {
    type Err = ();
    fn from_str(text: &str) -> Result<Self, ()> {
        match text {
            "ping" => Ok(Self::Ping),
            "download" => Ok(Self::Download),
            "upload" => Ok(Self::Upload),
            _ => Err(()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SpeedTest {
    pub url: String,
    pub kind: Kind,
    pub connections: usize,
    pub time: Duration,
    /// Where it lies in everything that the action does, from 0 to 1.
    pub progress: Range<f32>,
}

impl SpeedTest {
    pub fn check(&self, permissions: &Permissions) -> Result<(), String> {
        let request = WebRequest {
            method: "GET".to_string(),
            url: self.url.clone(),
            headers: Vec::new(),
            body: Vec::new(),
        };
        request.check(permissions)
    }

    #[cfg(not(windows))]
    pub fn run(
        self,
        _on_progress: impl Fn(protocol::Reply),
    ) -> Result<Vec<(&'static str, f64)>, String> {
        Err("measuring needs Windows".to_string())
    }
}

/// The usual time, and how much it differs from one to the next.
#[cfg_attr(not(any(windows, test)), expect(dead_code))]
fn summed_up(times: &[f64]) -> (f64, f64) {
    let mut sorted = times.to_vec();
    sorted.sort_by(f64::total_cmp);
    let usual = sorted.get(sorted.len() / 2).copied().unwrap_or_default();
    let steps = times.windows(2).map(|pair| (pair[1] - pair[0]).abs());
    let count = u32::try_from(times.len().saturating_sub(1)).unwrap_or(1);
    (usual, steps.sum::<f64>() / f64::from(count.max(1)))
}

#[cfg(windows)]
mod native {
    use super::{Kind, SpeedTest, summed_up};
    use crate::http::{Address, Connection};
    use protocol::Reply;
    use std::ops::Range;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::{Mutex, PoisonError};
    use std::thread;
    use std::time::{Duration, Instant};

    const PINGS: u16 = 12;
    /// Connections start slowly, which says nothing about their speed.
    const WARM_UP: Duration = Duration::from_millis(1500);
    const REPORT: Duration = Duration::from_millis(250);
    const UPLOAD_BYTES: u32 = 16 * 1024 * 1024;

    impl SpeedTest {
        /// Blocks until it is over.
        pub fn run(self, on_progress: impl Fn(Reply)) -> Result<Vec<(&'static str, f64)>, String> {
            match self.kind {
                Kind::Ping => self.ping(on_progress),
                Kind::Download | Kind::Upload => self.transfer(on_progress),
            }
        }

        fn report(&self, text: String, part: f32) -> Reply {
            let Range { start, end } = self.progress.clone();
            Reply::Progress {
                text,
                part: Some(start + (end - start) * part.clamp(0.0, 1.0)),
            }
        }

        fn ping(&self, on_progress: impl Fn(Reply)) -> Result<Vec<(&'static str, f64)>, String> {
            let address = Address::parse(&self.url)?;
            let connection = Connection::open(&address)?;
            // The first one also opens the connection.
            connection.drain(&address, |_| true)?;
            let mut times = Vec::new();
            for number in 0..PINGS {
                let part = f32::from(number) / f32::from(PINGS);
                on_progress(self.report("Ping".to_string(), part));
                let start = Instant::now();
                connection.drain(&address, |_| true)?;
                times.push(start.elapsed().as_secs_f64() * 1000.0);
            }
            let (usual, jitter) = summed_up(&times);
            Ok(vec![("milliseconds", usual), ("jitter", jitter)])
        }

        fn transfer(
            &self,
            on_progress: impl Fn(Reply),
        ) -> Result<Vec<(&'static str, f64)>, String> {
            let address = Address::parse(&self.url)?;
            let kilobytes = AtomicU32::new(0);
            let is_over = AtomicBool::new(false);
            let failure = Mutex::new(None);
            let transfer = || {
                let mut rest = 0;
                let mut count = |bytes: usize| {
                    rest += bytes;
                    kilobytes.fetch_add((rest / 1024) as u32, Ordering::Relaxed);
                    rest %= 1024;
                    !is_over.load(Ordering::Relaxed)
                };
                let connection = Connection::open(&address)?;
                while !is_over.load(Ordering::Relaxed) {
                    match self.kind {
                        Kind::Upload => connection.fill(&address, UPLOAD_BYTES, &mut count)?,
                        _ => connection.drain(&address, &mut count)?,
                    }
                }
                Ok::<_, String>(())
            };
            let name = if self.kind == Kind::Upload {
                "Upload"
            } else {
                "Download"
            };
            let megabits = thread::scope(|scope| {
                for _ in 0..self.connections {
                    scope.spawn(|| {
                        if let Err(e) = transfer() {
                            let mut failure =
                                failure.lock().unwrap_or_else(PoisonError::into_inner);
                            failure.get_or_insert(e);
                        }
                    });
                }
                let begin = Instant::now();
                let mut counted_from = (begin, 0);
                let mut megabits = 0.0;
                while begin.elapsed() < self.time + WARM_UP {
                    thread::sleep(REPORT);
                    let so_far = kilobytes.load(Ordering::Relaxed);
                    let has_failed = failure
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .is_some();
                    if has_failed && so_far == 0 {
                        break;
                    }
                    let (since, before) = counted_from;
                    let seconds = since.elapsed().as_secs_f64();
                    megabits = f64::from(so_far - before) * 1024.0 * 8.0 / 1e6 / seconds;
                    let elapsed = begin.elapsed();
                    let part = elapsed.as_secs_f32() / (self.time + WARM_UP).as_secs_f32();
                    on_progress(self.report(format!("{name} {megabits:.0} Mbps"), part));
                    if since == begin && elapsed >= WARM_UP {
                        counted_from = (Instant::now(), so_far);
                    }
                }
                is_over.store(true, Ordering::Relaxed);
                megabits
            });
            if kilobytes.load(Ordering::Relaxed) == 0 {
                let failure = failure.into_inner().unwrap_or_else(PoisonError::into_inner);
                return Err(failure.unwrap_or_else(|| "nothing arrived".to_string()));
            }
            Ok(vec![
                ("megabits", megabits),
                (
                    "megabytes",
                    f64::from(kilobytes.load(Ordering::Relaxed)) * 1024.0 / 1e6,
                ),
            ])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_slow_answer_does_not_change_the_usual_time() {
        let (usual, jitter) = summed_up(&[10.0, 12.0, 90.0, 11.0, 10.0]);
        assert!((usual - 11.0).abs() < 1e-9);
        assert!((jitter - 40.0).abs() < 1e-9);
        assert_eq!(summed_up(&[]), (0.0, 0.0));
    }

    #[test]
    fn asks_only_allowed_websites() {
        let allowed = Permissions::parse(&["network:speed.cloudflare.com".into()]).unwrap();
        let test = |url: &str| SpeedTest {
            url: url.to_string(),
            kind: Kind::Ping,
            connections: 1,
            time: Duration::from_secs(1),
            progress: 0.0..1.0,
        };
        assert!(
            test("https://speed.cloudflare.com/__down")
                .check(&allowed)
                .is_ok()
        );
        assert!(test("https://example.org/").check(&allowed).is_err());
    }
}
