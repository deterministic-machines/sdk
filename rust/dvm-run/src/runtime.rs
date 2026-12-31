use std::future::Future;
use std::pin::{Pin, pin};
use std::time::Duration;

use futures_util::future::{AbortHandle, Either, abortable, select};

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
