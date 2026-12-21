use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// Keeps files in memory after the first read.
#[derive(Default)]
pub struct Cache {
    files: Mutex<HashMap<PathBuf, String>>,
}

impl Cache {
    fn lookup(&self, path: &PathBuf) -> Option<String> {
        let files = self.files.lock().expect("no holder panics");
        files.get(path).cloned()
    }

    pub async fn read(&self, path: PathBuf) -> std::io::Result<String> {
        if let Some(text) = self.lookup(&path) {
            return Ok(text);
        }
        let text = tokio::fs::read_to_string(&path).await?;
        let mut files = self.files.lock().expect("no holder panics");
        files.insert(path, text.clone());
        Ok(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reads_a_file() {
        let cache = Cache::default();
        let text = cache.read("Cargo.toml".into()).await.unwrap();
        assert!(text.contains("shop"));
        assert!(cache.read("missing".into()).await.is_err());
    }
}
