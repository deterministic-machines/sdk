use std::future::Future;
use std::pin::{Pin, pin};
use std::time::Duration;

use futures_util::future::{AbortHandle, Either, abortable, select};
use tokio::sync::oneshot;

use crate::{Error, Result};

#[cfg(not(target_arch = "wasm32"))]
pub(crate) type Task<T> = Pin<Box<dyn Future<Output = T> + Send>>;
#[cfg(target_arch = "wasm32")]
pub(crate) type Task<T> = Pin<Box<dyn Future<Output = T>>>;

pub(crate) async fn sleep(duration: Duration) {
    #[cfg(not(target_arch = "wasm32"))]
    tokio::time::sleep(duration).await;
    #[cfg(target_arch = "wasm32")]
    gloo_timers::future::TimeoutFuture::new(duration.as_millis() as u32).await;
}

/// What `future` brings, or `None` if it takes longer than `limit`.
pub(crate) async fn within<F: Future>(limit: Duration, future: F) -> Option<F::Output> {
    match select(pin!(future), pin!(sleep(limit))).await {
        Either::Left((output, _)) => Some(output),
        Either::Right(_) => None,
    }
}

pub(crate) fn spawn(task: Task<()>) -> AbortHandle {
    let (task, handle) = abortable(task);
    let run = async move {
        let _ = task.await;
    };
    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        runtime.spawn(run);
    }
    #[cfg(target_arch = "wasm32")]
    wasm_bindgen_futures::spawn_local(run);
    handle
}

/// What `task` brings. If the caller gives up before then, it runs to its end
/// all the same, and what it brings is dropped.
pub(crate) async fn finishing<T: Send + 'static>(task: Task<Result<T>>) -> Result<T> {
    let (tell, told) = oneshot::channel();
    spawn(Box::pin(async move {
        let _ = tell.send(task.await);
    }));
    told.await.unwrap_or_else(|_| {
        Err(Error::Unexpected(
            "the runtime ended during a request".into(),
        ))
    })
}
