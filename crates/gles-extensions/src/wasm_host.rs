use anyhow::{Result, anyhow};
use wasmtime::{Engine, Module};

#[derive(Debug, Clone)]
pub struct WasmModuleSummary {
    pub exports: Vec<String>,
    pub imports: Vec<String>,
    pub byte_len: usize,
}

/// 基于 `wasmtime 52` 的纯 Rust Zed WASM 扩展沙箱引擎。
pub struct WasmExtensionRuntime {
    engine: Engine,
}

impl WasmExtensionRuntime {
    pub fn new() -> Result<Self> {
        let engine = Engine::default();
        Ok(Self { engine })
    }

    pub fn inspect_module(&self, wasm_bytes: &[u8]) -> Result<WasmModuleSummary> {
        let module = Module::new(&self.engine, wasm_bytes)
            .map_err(|e| anyhow!("WASM 扩展模块校验或编译失败: {e}"))?;
        let exports = module.exports().map(|e| e.name().to_string()).collect();
        let imports = module
            .imports()
            .map(|i| format!("{}::{}", i.module(), i.name()))
            .collect();
        Ok(WasmModuleSummary {
            exports,
            imports,
            byte_len: wasm_bytes.len(),
        })
    }
}
