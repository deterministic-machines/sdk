mod screen;
use std::sync::Arc;

use crate::{
    BranchHandle, Client, Command, Events, Input, Point, Reply, SandboxHandle, ServiceHandle,
    client, failure,
};
use pyo3::{
    exceptions::PyRuntimeError,
    prelude::*,
    types::{PyBytes, PyList},
};

#[pymodule]
fn _dvm(module: &Bound<'_, PyModule>) -> PyResult<()> {
    screen::register(module)?;
    module.add_function(wrap_pyfunction!(open, module)?)?;
    module.add("DEFAULT_API_URL", dvm_run::DEFAULT_API_URL)
}

#[pyfunction]
fn open(url: String, key: Option<String>) -> Client {
    Client(Arc::new(client(url, key)))
}

fn value(py: Python<'_>, reply: Reply) -> PyResult<Py<PyAny>> {
    let json = |text: String| py.import("json")?.call_method1("loads", (text,));
    Ok(match reply {
        Reply::Json(text) => json(text)?.unbind(),
        Reply::Bytes(data) => PyBytes::new(py, &data).into_any().unbind(),
        Reply::Frame(text, data) => (json(text)?, PyBytes::new(py, &data))
            .into_pyobject(py)?
            .into_any()
            .unbind(),
        Reply::Output(code, out, err) => (code, PyBytes::new(py, &out), PyBytes::new(py, &err))
            .into_pyobject(py)?
            .into_any()
            .unbind(),
        Reply::Service(s) => Py::new(py, ServiceHandle(Arc::new(s)))?.into_any(),
        Reply::Sandbox(s) => Py::new(py, SandboxHandle(Arc::from(s)))?.into_any(),
        Reply::Branches(branches) => {
            let handles = branches
                .into_iter()
                .map(|branch| Py::new(py, BranchHandle(Arc::new(branch.into()))))
                .collect::<PyResult<Vec<_>>>()?;
            PyList::new(py, handles)?.into_any().unbind()
        }
        Reply::Command(c) => Py::new(py, Command(Arc::new(c)))?.into_any(),
        Reply::Point(p) => Py::new(py, Point(Arc::from(p)))?.into_any(),
        Reply::Input(input) => Py::new(py, Input(Arc::new(input)))?.into_any(),
        Reply::Events(events) => {
            Py::new(py, Events(Arc::new(tokio::sync::Mutex::new(events))))?.into_any()
        }
    })
}

impl Drop for BranchHandle {
    fn drop(&mut self) {
        // Python frees it on its own thread, where a branch no one took
        // couldn't spawn its stop.
        let _runtime = pyo3_async_runtimes::tokio::get_runtime().enter();
        drop(self.0.take());
    }
}

pub(super) fn schedule(
    py: Python<'_>,
    future: impl Future<Output = crate::Result<Reply>> + Send + 'static,
) -> PyResult<Bound<'_, PyAny>> {
    pyo3_async_runtimes::tokio::future_into_py(py, async move {
        let reply = future
            .await
            .map_err(|error| PyRuntimeError::new_err(failure(error)))?;
        Python::attach(|py| value(py, reply))
    })
}

macro_rules! expose {
    ($name:ident ($ty:ty) as $this:ident { $( $method:ident ($($arg:ident:$kind:ty),*) $([$data:ident])? => $body:expr, )* }) => {
        #[pyo3::pyclass(frozen, module="dvm._dvm")]
        pub struct $name(Arc<$ty>);

        #[pyo3::pymethods]
        impl $name {
            $(
                fn $method<'py>(&self, py:pyo3::Python<'py>, _args:String, $($data: Option<Vec<u8>>,)?) -> pyo3::PyResult<pyo3::Bound<'py,pyo3::PyAny>> {
                    let $this = self.0.clone();
                    python::schedule(py, async move {
                        unpack!(_args, $($arg:$kind),*);
                        $body
                    })
                }
            )*
        }
    };
}
