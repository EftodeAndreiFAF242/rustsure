use std::{future::Future, time::Duration};

/// Remembers loaded values for some time. Clones share the same values.
#[derive(Clone)]
pub struct Cache {}

impl Cache {
    pub fn new(ttl: Duration) -> Cache {
        let _ = ttl;
        todo!()
    }

    /// The value for `key`, loaded with `load` when it is missing or too old.
    pub async fn get<F, Fut>(&self, key: &str, load: F) -> Result<String, String>
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<String, String>> + Send + 'static,
    {
        let _ = (key, load);
        todo!()
    }
}
