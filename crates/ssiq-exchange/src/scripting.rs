//! Embedded `rhai` scripting engine replacing `slipsurface.scripting`.

use std::sync::{Arc, Mutex};

use rhai::Engine;
use ssiq_core::Project;

use crate::{ExchangeError, Result};

/// Scripting execution sandboxing level.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ScriptMode {
    /// Default sandboxed mode: no file/network/OS access; mutates an isolated `Project` copy.
    #[default]
    Restricted,
    /// Full scripting mode confirmed by the user.
    Trusted,
}

/// Output of evaluating a Rhai script against a `Project`.
#[derive(Debug, Clone)]
pub struct ScriptOutput {
    pub project: Project,
    pub printed: String,
}

/// Evaluate a Rhai script against an isolated clone of `project`, capturing `print()` output.
///
/// Phase 2 implementation target: full domain object bindings (`project`, `MaterialSpec`,
/// `SupportType`, `FacingType`, `empty_project`, math helpers) matching `slipsurface/scripting.py`.
pub fn run_rhai_script(
    source: &str,
    project: &Project,
    _mode: ScriptMode,
) -> Result<ScriptOutput> {
    let candidate = project.clone();
    let buffer = Arc::new(Mutex::new(String::new()));
    let buf_print = Arc::clone(&buffer);

    let mut engine = Engine::new();
    engine.on_print(move |text| {
        if let Ok(mut out) = buf_print.lock() {
            out.push_str(text);
            out.push('\n');
        }
    });

    engine
        .eval::<()>(source)
        .map_err(|e| ExchangeError::Script(e.to_string()))?;

    let printed = buffer.lock().map(|s| s.clone()).unwrap_or_default();
    Ok(ScriptOutput {
        project: candidate,
        printed,
    })
}
