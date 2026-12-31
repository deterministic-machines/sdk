mod runtime;
mod screen;

use crate::{
    BranchHandle, Client, Command, Events, Input, Point, Reply, SandboxHandle, ServiceHandle,
    client, failure,
};
use pyo3::{
    exceptions::PyRuntimeError,
    prelude::*,
    types::{PyBytes, PyList},
};
pub(crate) use runtime::Owned;
use runtime::Runtime;

#[pymodule]
fn _dvm(module: &Bound<'_, PyModule>) -> PyResult<()> {
    screen::register(module)?;
    module.add_function(wrap_pyfunction!(open, module)?)?;
    module.add("DEFAULT_API_URL", dvm_run::DEFAULT_API_URL)
}

#[pyfunction]
fn open(py: Python<'_>, url: String, key: Option<String>) -> PyResult<Client> {
    Ok(Client(Runtime::current(py)?.own(client(url, key))))
}

fn value(py: Python<'_>, runtime: Runtime, reply: Reply) -> PyResult<Py<PyAny>> {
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
        Reply::Service(s) => Py::new(py, ServiceHandle(runtime.own(s)))?.into_any(),
        Reply::Sandbox(s) => Py::new(py, SandboxHandle(runtime.own(*s)))?.into_any(),
        Reply::Branches(branches) => {
            let handles = branches
                .into_iter()
                .map(|branch| Py::new(py, BranchHandle(runtime.own(branch.into()))))
                .collect::<PyResult<Vec<_>>>()?;
            PyList::new(py, handles)?.into_any().unbind()
        }
        Reply::Command(c) => Py::new(py, Command(runtime.own(c)))?.into_any(),
        Reply::Point(p) => Py::new(py, Point(runtime.own(*p)))?.into_any(),
        Reply::Input(input) => Py::new(py, Input(runtime.own(input)))?.into_any(),
        Reply::Events(events) => {
            Py::new(py, Events(runtime.own(tokio::sync::Mutex::new(events))))?.into_any()
        }
    })
}

/// What Python gets for a call that ran on `runtime`.
pub(crate) fn answer(runtime: Runtime, reply: crate::Result<Reply>) -> PyResult<Py<PyAny>> {
    let reply = reply.map_err(|error| PyRuntimeError::new_err(failure(error)))?;
    Python::attach(|py| value(py, runtime, reply))
}

macro_rules! expose {
    ($name:ident ($ty:ty) as $this:ident { $( $method:ident ($($arg:ident:$kind:ty),*) $([$data:ident])? => $body:expr, )* }) => {
        #[pyo3::pyclass(frozen, module="dvm._dvm")]
        pub struct $name(python::Owned<$ty>);

        #[pyo3::pymethods]
        impl $name {
            $(
                fn $method<'py>(&self, py:pyo3::Python<'py>, _args:String, $($data: Option<Vec<u8>>,)?) -> pyo3::PyResult<pyo3::Bound<'py,pyo3::PyAny>> {
                    self.0.schedule(py, |$this, runtime| async move {
                        let reply = async {
                            unpack!(_args, $($arg:$kind),*);
                            $body
                        };
                        python::answer(runtime, reply.await)
                    })
                }
            )*
        }
    };
}
