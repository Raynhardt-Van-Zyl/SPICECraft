use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn chrono_lite_date() -> String {
    let now = SystemTime::now();
    let duration = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = duration.as_secs();
    format!("{}", secs)
}
