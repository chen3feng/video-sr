use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::procutil::JobControl;

#[derive(Default)]
pub struct BatchState {
    pub running: AtomicBool,
    pub control: Arc<JobControl>,
    pub next_id: AtomicU64,
}

impl BatchState {
    pub fn new_job_id(&self) -> String {
        let n = self.next_id.fetch_add(1, Ordering::SeqCst);
        let millis = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        format!("job-{millis}-{n}")
    }
}

#[derive(Default)]
pub struct AppState {
    pub batch: Arc<BatchState>,
    pub downloads: Mutex<HashSet<String>>,
}
