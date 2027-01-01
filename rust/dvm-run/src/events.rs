use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use dvm_api::{ControllerEvent, Following};
use eventsource_stream::Eventsource;
use futures_util::{Stream, StreamExt};

use crate::client::is_outage;
use crate::{Client, Controller, Error, Result, runtime};

#[cfg(not(target_arch = "wasm32"))]
type Changes = Pin<Box<dyn Stream<Item = Result<ControllerEvent>> + Send>>;
#[cfg(target_arch = "wasm32")]
type Changes = Pin<Box<dyn Stream<Item = Result<ControllerEvent>>>>;

/// A new Ready event starts a fresh snapshot, including after a disconnection.
pub struct Events {
    client: Arc<Controller>,
    following: Following,
    stream: Option<Changes>,
    retry: Option<Duration>,
    was_ready: bool,
}

impl Client {
    pub fn events(&self, following: Following) -> Events {
        Events {
            client: self.controller(),
            following,
            stream: None,
            retry: None,
            was_ready: false,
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
            let bytes = self.client.event_stream(self.following).await?;
            let events = bytes.eventsource().map(|event| {
                let message = event.map_err(|e| Error::Network {
                    context: e.to_string(),
                    source: None,
                })?;
                serde_json::from_str(&message.data).map_err(|e| Error::Unexpected(e.to_string()))
            });
            let known = events
                .filter(|event| std::future::ready(!matches!(event, Ok(ControllerEvent::Unknown))));
            self.stream = Some(Box::pin(known));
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
            Ok(ControllerEvent::Ready) => {
                self.retry = Some(Duration::from_secs(2));
                self.was_ready = true;
            }
            Err(_) => self.stream = None,
            _ => {}
        }
        next
    }

    /// As [`Self::next`], but once it was ready it reconnects through an outage
    /// of any length, so that only a refusal ends it.
    pub async fn next_through_outages(&mut self) -> Result<ControllerEvent> {
        loop {
            match self.next().await {
                Err(error) if self.was_ready && is_outage(&error) => {}
                next => return next,
            }
        }
    }
}
