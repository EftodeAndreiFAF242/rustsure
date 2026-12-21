use std::{
    collections::HashMap,
    future::Future,
    sync::{Arc, Mutex},
    time::Duration,
};

use tokio::{sync::watch, time::Instant};

type Answer = Option<Result<String, String>>;

enum Entry {
    Loading(watch::Receiver<Answer>),
    Ready(String, Instant),
}

/// Remembers loaded values for some time. Clones share the same values.
#[derive(Clone)]
pub struct Cache {
    ttl: Duration,
    entries: Arc<Mutex<HashMap<String, Entry>>>,
}

impl Cache {
    pub fn new(ttl: Duration) -> Cache {
        Cache { ttl, entries: Arc::default() }
    }

    /// The value for `key`, loaded with `load` when it is missing or too old.
    pub async fn get<F, Fut>(&self, key: &str, load: F) -> Result<String, String>
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<String, String>> + Send + 'static,
    {
        let mut answer = match self.join(key, load) {
            Ok(value) => return Ok(value),
            Err(answer) => answer,
        };
        match answer.wait_for(Option::is_some).await {
            Ok(value) => value.clone().unwrap_or_else(|| Err("no answer".into())),
            Err(_) => Err("the load stopped without an answer".into()),
        }
    }

    /// A fresh value, or the place where the answer of the running load appears.
    fn join<F, Fut>(&self, key: &str, load: F) -> Result<String, watch::Receiver<Answer>>
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<String, String>> + Send + 'static,
    {
        let mut entries = self.entries.lock().expect("no holder panics");
        match entries.get(key) {
            Some(Entry::Ready(value, since)) if since.elapsed() < self.ttl => return Ok(value.clone()),
            Some(Entry::Loading(answer)) => return Err(answer.clone()),
            _ => {}
        }
        let (send, answer) = watch::channel(None);
        entries.insert(key.to_owned(), Entry::Loading(answer.clone()));
        drop(entries);
        let (cache, key) = (self.clone(), key.to_owned());
        // The load has its own task, so no caller can take it down by leaving.
        tokio::spawn(async move {
            let result = tokio::spawn(async move { load().await }).await;
            let result = result.unwrap_or_else(|_| Err("the load panicked".into()));
            {
                let mut entries = cache.entries.lock().expect("no holder panics");
                entries.retain(|_, e| !matches!(e, Entry::Ready(_, since) if since.elapsed() >= cache.ttl));
                match &result {
                    Ok(value) => entries.insert(key, Entry::Ready(value.clone(), Instant::now())),
                    Err(_) => entries.remove(&key),
                };
            }
            send.send_replace(Some(result));
        });
        Err(answer)
    }
}
