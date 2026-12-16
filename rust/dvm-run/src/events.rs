use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use dvm_api::{ControllerEvent, RunId};
use eventsource_stream::Eventsource;
use futures_util::{Stream, StreamExt};

use crate::{Client, Controller, Error, Result, runtime};

#[cfg(not(target_arch = "wasm32"))]
type Changes = Pin<Box<dyn Stream<Item = Result<ControllerEvent>> + Send>>;
#[cfg(target_arch = "wasm32")]
type Changes = Pin<Box<dyn Stream<Item = Result<ControllerEvent>>>>;

/// A new Ready event starts a fresh snapshot, including after a disconnection.
pub struct Events {
    client: Arc<Controller>,
    output: Option<RunId>,
    stream: Option<Changes>,
    retry: Option<Duration>,
}

impl Client {
    pub fn events(&self, output: Option<RunId>) -> Events {
        Events {
            client: self.controller(),
            output,
            stream: None,
            retry: None,
        }
    }
}

impl Events {
    /// On a broken stream the next read reconnects with backoff.
    pub async fn next(&mut self) -> Result<ControllerEvent> {
        if self.stream.is_none() {
            if let Some(delay) = self.retry {
                runtime::sleep(delay).await;
            }
            self.retry = Some(self.retry.map_or(Duration::from_secs(2), |d| {
                (2 * d).min(Duration::from_secs(60))
            }));
            let response = self.client.event_stream(self.output).await?;
            let events = response.bytes_stream().eventsource().map(|event| {
                let message = event.map_err(|e| Error::Network {
                    context: e.to_string(),
                    source: None,
                })?;
                serde_json::from_str(&message.data).map_err(|e| Error::Unexpected(e.to_string()))
            });
            self.stream = Some(Box::pin(events));
        }
        let next = self
            .stream
            .as_mut()
            .unwrap()
            .next()
            .await
            .unwrap_or_else(|| {
                Err(Error::Network {
                    context: "event stream closed".into(),
                    source: None,
                })
            });
        match &next {
            Ok(ControllerEvent::Ready) => self.retry = Some(Duration::from_secs(2)),
            Err(_) => self.stream = None,
            _ => {}
        }
        next
    }
}
