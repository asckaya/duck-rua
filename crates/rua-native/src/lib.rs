use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use agentd_core::voice::Voice;
use agentd_core::{DuckOptions, Map, Tof};
use agentd_mcp::catalog;
use agentd_mcp::tools::Tools;
use agentd_test_support::{FakeOptions, MapControl, MapOptions, spawn_mapd, spawn_with};
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3_async_runtimes::tokio::future_into_py;
use serde_json::{Value, json};

static NEXT: AtomicU64 = AtomicU64::new(0);

#[pyclass]
struct Native {
    tools: RwLock<Option<Arc<Tools>>>,
    enabled: Vec<&'static str>,
    brief: bool,
    map: Option<Map>,
    mapd: Option<MapControl>,
    dir: PathBuf,
}

#[pymethods]
impl Native {
    #[new]
    #[pyo3(signature = (tools = "all", brief = false, speed = 1.0, x = 0.0, y = 0.0, yaw = 0.0, sitting = false, fallen = false))]
    #[allow(clippy::too_many_arguments)]
    fn new(
        tools: &str,
        brief: bool,
        speed: f64,
        x: f64,
        y: f64,
        yaw: f64,
        sitting: bool,
        fallen: bool,
    ) -> PyResult<Self> {
        let enabled = catalog::select(tools).map_err(PyValueError::new_err)?;
        // A unix socket path is capped at ~100 bytes, and a test temp directory can be longer
        // than that; the scratch directory is ours, so keep it short.
        let dir =
            std::env::temp_dir().join(format!("rua-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).map_err(|error| PyRuntimeError::new_err(error.to_string()))?;
        let runtime = pyo3_async_runtimes::tokio::get_runtime();
        let (map, mapd) = runtime
            .block_on(spawn_mapd(&dir, MapOptions::default()))
            .map_err(|error| PyRuntimeError::new_err(error.to_string()))?;
        let options = FakeOptions { speed, x, y, yaw, sitting, fallen, ..FakeOptions::default() };
        let duck_options = DuckOptions { map: Some(map.clone()), ..DuckOptions::default() };
        let (duck, _control) = runtime.block_on(spawn_with(options, duck_options));
        let tools = Tools::new(duck, Voice::silent(), None, Tof::absent("native")).with_places(dir.join("places.json"));
        Ok(Self { tools: RwLock::new(Some(Arc::new(tools))), enabled, brief, map: Some(map), mapd: Some(mapd), dir })
    }

    fn tools_json(&self) -> PyResult<String> {
        let tools: Vec<Value> = catalog::CATALOG
            .iter()
            .filter(|tool| self.enabled.contains(&tool.name))
            .map(|tool| {
                let description = if self.brief {
                    tool.description.split_once(". ").map_or(tool.description, |(first, _)| first)
                } else {
                    tool.description
                };
                json!({"name": tool.name, "description": description, "inputSchema": (tool.schema)()})
            })
            .collect();
        serde_json::to_string(&json!({"tools": tools})).map_err(|error| PyValueError::new_err(error.to_string()))
    }

    fn call<'py>(&self, py: Python<'py>, tool: String, args: String) -> PyResult<Bound<'py, PyAny>> {
        if !self.enabled.contains(&tool.as_str()) {
            return Err(PyValueError::new_err(format!("tool {tool} is not enabled")));
        }
        let tools = self.tools.read().map_err(|_| PyRuntimeError::new_err("closed"))?.clone();
        let tools = tools.ok_or_else(|| PyRuntimeError::new_err("closed"))?;
        let args: Value = serde_json::from_str(&args).map_err(|error| PyValueError::new_err(error.to_string()))?;
        future_into_py(py, async move {
            let output = tools.call(&tool, args).await;
            let shape = output.to_json();
            Ok(serde_json::to_string(&shape).expect("a shape the tools built must serialise"))
        })
    }

    fn call_now(&self, tool: String, args: String) -> PyResult<String> {
        if !self.enabled.contains(&tool.as_str()) {
            return Err(PyValueError::new_err(format!("tool {tool} is not enabled")));
        }
        let tools = self.tools.read().map_err(|_| PyRuntimeError::new_err("closed"))?.clone();
        let tools = tools.ok_or_else(|| PyRuntimeError::new_err("closed"))?;
        let args: Value = serde_json::from_str(&args).map_err(|error| PyValueError::new_err(error.to_string()))?;
        let output = pyo3_async_runtimes::tokio::get_runtime().block_on(async move { tools.call(&tool, args).await });
        let shape = output.to_json();
        Ok(serde_json::to_string(&shape).expect("a shape the tools built must serialise"))
    }

    fn close(&self) {
        if let Ok(mut tools) = self.tools.write() {
            *tools = None;
        }
        if let Some(map) = &self.map {
            map.stop();
        }
        if let Some(mapd) = &self.mapd {
            mapd.stop();
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Drop for Native {
    fn drop(&mut self) {
        self.close();
    }
}

#[pymodule]
fn native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Native>()?;
    Ok(())
}
