use nexara_learning::{LearningScorer, ToolUsageEvent, ToolUsageSignalStore};
use std::collections::{HashMap, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, Write};
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct JsonlUsageSignalStore {
    path: PathBuf,
}

impl JsonlUsageSignalStore {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }
}

impl ToolUsageSignalStore for JsonlUsageSignalStore {
    fn record(&self, event: ToolUsageEvent) -> anyhow::Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut file = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&self.path)?;
        let mut line = serde_json::to_vec(&event)?;
        line.push(b'\n');
        file.lock()?;
        file.write_all(&line)?;
        Ok(())
    }

    fn score_tools(&self, names: &[&str], scorer: &LearningScorer) -> anyhow::Result<Vec<f32>> {
        let mut windows: HashMap<_, _> = names
            .iter()
            .map(|&name| (name, (0, VecDeque::new())))
            .collect();
        if !windows.is_empty() {
            self.scan(|event| {
                if let Some((latest, events)) = windows.get_mut(event.tool_name.as_str()) {
                    *latest = (*latest).max(event.timestamp_unix_ms);
                    if events.len() == LearningScorer::WINDOW {
                        events.pop_front();
                    }
                    events.push_back(event);
                }
            })?;
        }
        Ok(names
            .iter()
            .map(|name| {
                let (latest, events) = windows.get_mut(name).expect("requested window");
                scorer
                    .explain_events_at(events.make_contiguous(), *latest)
                    .adjustment
            })
            .collect())
    }

    fn events_for_tool(&self, tool_name: &str) -> anyhow::Result<Vec<ToolUsageEvent>> {
        let mut events = Vec::new();
        self.scan(|event| {
            if event.tool_name == tool_name {
                events.push(event);
            }
        })?;
        Ok(events)
    }
}

impl JsonlUsageSignalStore {
    fn scan(&self, mut visit: impl FnMut(ToolUsageEvent)) -> anyhow::Result<()> {
        let file = match fs::File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        // Hold the shared lock only to capture the length of the committed
        // prefix. Writers can append while the snapshot is scored.
        file.lock_shared()?;
        let length = file.metadata()?.len();
        file.unlock()?;
        let reader = std::io::BufReader::new(std::io::Read::take(file, length));
        for line in reader.split(b'\n') {
            if let Ok(event) = serde_json::from_slice(&line?) {
                visit(event);
            }
        }
        Ok(())
    }
}
