//! The tokio runtime that Python's calls run on, one for each process: a fork
//! copies the runtime but not its threads.

use std::{
    mem::ManuallyDrop,
    pin::Pin,
    process,
    sync::{Arc, Mutex},
};

use pyo3::{exceptions::PyRuntimeError, prelude::*};
use pyo3_async_runtimes::{TaskLocals, generic};
use serde_json::json;
use tokio::task::{self, JoinError, JoinHandle};

#[derive(Clone, Copy)]
pub(crate) struct Runtime {
    tokio: &'static tokio::runtime::Runtime,
    process: u32,
}

impl Runtime {
    /// This process's runtime, started at the first call.
    pub(super) fn current(_attached: Python<'_>) -> PyResult<Self> {
        // Locked only while attached to Python, as `os.fork` is too, so that
        // no child finds it locked.
        static CURRENT: Mutex<Option<Runtime>> = Mutex::new(None);
        let mut current = CURRENT.lock().unwrap();
        if let Some(runtime) = *current
            && runtime.is_here()
        {
            return Ok(runtime);
        }
        let tokio = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?;
        Ok(*current.insert(Self {
            tokio: Box::leak(Box::new(tokio)),
            process: process::id(),
        }))
    }

    fn is_here(self) -> bool {
        self.process == process::id()
    }

    pub(super) fn own<T>(self, value: T) -> Owned<T> {
        Owned {
            value: ManuallyDrop::new(Arc::new(value)),
            runtime: self,
        }
    }
}

/// A value whose connections and tasks live on `runtime`, so that it works
/// only in the process that made it.
pub(crate) struct Owned<T> {
    value: ManuallyDrop<Arc<T>>,
    runtime: Runtime,
}

impl<T> Owned<T> {
    /// What `call` makes of the value, as an awaitable.
    pub(crate) fn schedule<'py, F, R>(
        &self,
        py: Python<'py>,
        call: impl FnOnce(Arc<T>, Runtime) -> F,
    ) -> PyResult<Bound<'py, PyAny>>
    where
        F: Future<Output = PyResult<R>> + Send + 'static,
        R: for<'a> IntoPyObject<'a> + Send + 'static,
    {
        if !self.runtime.is_here() {
            let message = "made before this process forked, and works only in its parent: \
                connect anew here";
            return Err(PyRuntimeError::new_err(
                json!({ "message": message }).to_string(),
            ));
        }
        let _entered = self.runtime.tokio.enter();
        let future = call(Arc::clone(&self.value), self.runtime);
        generic::future_into_py::<Entered, _, _>(py, future)
    }
}

impl<T> Drop for Owned<T> {
    fn drop(&mut self) {
        // In a forked child it's left as it is: its sockets are registered
        // with an epoll that the parent shares, and its locks may be held by
        // threads that aren't there.
        if self.runtime.is_here() {
            // Python frees it on its own thread, where a branch no one took
            // couldn't spawn its stop.
            let _entered = self.runtime.tokio.enter();
            // SAFETY: nothing uses the value after this.
            unsafe { ManuallyDrop::drop(&mut self.value) }
        }
    }
}

/// The runtime that the thread has entered. The crate's own is one for good,
/// in a forked child too.
struct Entered;

impl generic::Runtime for Entered {
    type JoinError = JoinError;
    type JoinHandle = JoinHandle<()>;

    fn spawn<F: Future<Output = ()> + Send + 'static>(future: F) -> JoinHandle<()> {
        task::spawn(future)
    }

    fn spawn_blocking<F: FnOnce() + Send + 'static>(call: F) -> JoinHandle<()> {
        task::spawn_blocking(call)
    }
}

/// No future here calls Python's coroutines, which is what the locals are for.
impl generic::ContextExt for Entered {
    fn scope<F, R>(_: TaskLocals, future: F) -> Pin<Box<dyn Future<Output = R> + Send>>
    where
        F: Future<Output = R> + Send + 'static,
    {
        Box::pin(future)
    }

    fn get_task_locals() -> Option<TaskLocals> {
        None
    }
}
