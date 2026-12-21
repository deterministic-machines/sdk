use dvm_run::{DesktopInput, screen};
use pyo3::{exceptions::PyValueError, prelude::*, types::PyBytes};

pub(super) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(desktop_request, module)?)?;
    module.add_function(wrap_pyfunction!(encode_desktop_input, module)?)?;
    module.add_function(wrap_pyfunction!(decode_stop_screen, module)?)?;
    module.add_function(wrap_pyfunction!(decode_screen_file, module)?)?;
    module.add_class::<LiveScreen>()?;
    module.add_class::<Film>()?;
    module.add_class::<FilmFrame>()?;
    module.add_class::<Picture>()?;
    module.add("FILM_FORMAT", screen::FILM_FORMAT)
}

fn invalid(error: impl std::fmt::Display) -> PyErr {
    PyValueError::new_err(error.to_string())
}

/// Request for CommandInput.run on a desktop image.
#[pyfunction]
fn desktop_request(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
    py.import("json")?.call_method1(
        "loads",
        (serde_json::to_string(&dvm_run::desktop_request()).map_err(invalid)?,),
    )
}

#[pyfunction]
fn encode_desktop_input<'py>(py: Python<'py>, event: &str) -> PyResult<Bound<'py, PyBytes>> {
    let input = serde_json::from_str::<DesktopInput>(event).map_err(invalid)?;
    Ok(PyBytes::new(py, &input.encode().map_err(invalid)?))
}

/// A complete row-major RGBA8 picture.
#[pyclass(frozen, get_all, module = "dvm")]
struct Picture {
    width: usize,
    height: usize,
    rgba: Py<PyBytes>,
}

fn picture(py: Python<'_>, screen: &screen::Screen) -> PyResult<Option<Picture>> {
    Ok(screen.picture().map_err(invalid)?.map(|p| Picture {
        width: p.width,
        height: p.height,
        rgba: PyBytes::new(py, &p.rgba).unbind(),
    }))
}

/// Decode the payload and size from a held stop.
#[pyfunction]
fn decode_stop_screen(py: Python<'_>, compressed: &[u8], size: u32) -> PyResult<Option<Picture>> {
    picture(
        py,
        &screen::Screen::from_stop(compressed, size).map_err(invalid)?,
    )
}

/// Draw an uncompressed framebuffer file.
#[pyfunction]
fn decode_screen_file(py: Python<'_>, data: Vec<u8>) -> PyResult<Option<Picture>> {
    picture(py, &screen::Screen::from_file(data))
}

/// One running screen. Apply the records in successive live_screen answers.
#[pyclass(module = "dvm")]
struct LiveScreen(screen::Screen);

#[pymethods]
impl LiveScreen {
    #[new]
    fn new() -> Self {
        Self(screen::Screen::default())
    }

    fn apply(&mut self, py: Python<'_>, records: &[u8]) -> PyResult<Option<Picture>> {
        self.0.apply_live(records).map_err(invalid)?;
        picture(py, &self.0)
    }
}

/// An event in a recording, with its time in nanoseconds and optional picture.
#[pyclass(frozen, get_all, module = "dvm")]
struct FilmFrame {
    index: usize,
    event: u64,
    recording_ns: u64,
    picture: Option<Py<Picture>>,
}

/// Incrementally read a recorded desktop and seek to any complete frame.
#[pyclass(module = "dvm")]
struct Film(screen::Film);

#[pymethods]
impl Film {
    #[new]
    fn new() -> Self {
        Self(screen::Film::default())
    }

    #[getter]
    fn read(&self) -> u64 {
        self.0.read()
    }
    fn __len__(&self) -> usize {
        self.0.history().len()
    }

    #[pyo3(signature=(data,offset=None))]
    fn push(&mut self, data: &[u8], offset: Option<u64>) -> PyResult<()> {
        self.0
            .push(offset.unwrap_or(self.0.read()), data)
            .map_err(invalid)
    }

    fn frame_at(&mut self, py: Python<'_>, recording_ns: u64) -> PyResult<Option<FilmFrame>> {
        let Some(frame) = self.0.frame_at(recording_ns).map_err(invalid)? else {
            return Ok(None);
        };
        Ok(Some(FilmFrame {
            index: frame.index,
            event: frame.point.event,
            recording_ns: frame.point.recording_ns,
            picture: picture(py, frame.screen)?
                .map(|p| Py::new(py, p))
                .transpose()?,
        }))
    }
}
