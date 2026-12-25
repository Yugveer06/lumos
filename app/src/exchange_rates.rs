//! Keeps the calculator's exchange rates current in the background.

use launcher::plugins::calculator::ExchangeRates;
use runtime::{FileStorage, StorageApi};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const FEED_URL: &str =
    "https://cdn.jsdelivr.net/npm/@fawazahmed0/currency-api@latest/v1/currencies/usd.min.json";
const FEED_KEY: &str = "exchange-rates";
const FETCHED_AT_KEY: &str = "exchange-rates-fetched-at";
const REFRESH_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
const DISABLED_CHECK_INTERVAL: Duration = Duration::from_secs(60);
const RETRY_INTERVAL: Duration = Duration::from_secs(15 * 60);

pub fn keep_current(
    rates: Arc<ExchangeRates>,
    storage: Arc<FileStorage>,
    is_enabled: impl Fn() -> bool + Send + 'static,
) {
    std::thread::spawn(move || {
        let stored = storage.load(FEED_KEY).is_some_and(|feed| rates.load(&feed));
        if stored && let Some(age) = age_of_stored_feed(&storage) {
            std::thread::sleep(REFRESH_INTERVAL.saturating_sub(age));
        }
        loop {
            if !is_enabled() {
                std::thread::sleep(DISABLED_CHECK_INTERVAL);
                continue;
            }
            let wait = match fetch(&rates, &storage) {
                Ok(()) => REFRESH_INTERVAL,
                Err(e) => {
                    eprintln!("Failed to update exchange rates: {e}");
                    RETRY_INTERVAL
                }
            };
            std::thread::sleep(wait);
        }
    });
}

fn fetch(rates: &ExchangeRates, storage: &FileStorage) -> Result<(), String> {
    let body = updater::http::fetch_url(FEED_URL).map_err(|e| e.to_string())?;
    let feed = String::from_utf8(body).map_err(|e| e.to_string())?;
    if !rates.load(&feed) {
        return Err("unexpected feed format".to_string());
    }
    storage
        .save(FEED_KEY, &feed)
        .and_then(|()| storage.save(FETCHED_AT_KEY, &seconds_since_epoch().to_string()))
        .map_err(|e| e.to_string())
}

fn age_of_stored_feed(storage: &FileStorage) -> Option<Duration> {
    let fetched_at: u64 = storage.load(FETCHED_AT_KEY)?.parse().ok()?;
    seconds_since_epoch()
        .checked_sub(fetched_at)
        .map(Duration::from_secs)
}

fn seconds_since_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}
