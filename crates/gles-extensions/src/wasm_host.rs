use anyhow::{Result, anyhow};
use wasmparser::{Parser, Payload, Validator};

#[derive(Debug, Clone)]
pub struct WasmModuleSummary {
    pub exports: Vec<String>,
    pub imports: Vec<String>,
    pub byte_len: usize,
}

/// 基于 Bytecode Alliance 官方 `wasmparser` 的轻量纯 Rust Zed WASM 扩展校验与元数据解析引擎。
/// 完整执行 WebAssembly 规范验证并提取导入/导出符号，无需打包庞大的 Cranelift JIT 编译器。
pub struct WasmExtensionRuntime;

impl WasmExtensionRuntime {
    pub fn new() -> Result<Self> {
        Ok(Self)
    }

    pub fn inspect_module(&self, wasm_bytes: &[u8]) -> Result<WasmModuleSummary> {
        let mut validator = Validator::new();
        let mut exports = Vec::new();
        let mut imports = Vec::new();

        for payload in Parser::new(0).parse_all(wasm_bytes) {
            let payload = payload.map_err(|e| anyhow!("WASM 扩展模块解析失败: {e}"))?;
            validator
                .payload(&payload)
                .map_err(|e| anyhow!("WASM 扩展模块校验失败: {e}"))?;

            match payload {
                Payload::ExportSection(reader) => {
                    for exp in reader {
                        let exp = exp.map_err(|e| anyhow!("读取 WASM 导出表失败: {e}"))?;
                        exports.push(exp.name.to_string());
                    }
                }
                Payload::ImportSection(reader) => {
                    for group in reader {
                        let group = group.map_err(|e| anyhow!("读取 WASM 导入表失败: {e}"))?;
                        for item in group {
                            let (_, imp) = item.map_err(|e| anyhow!("读取 WASM 导入项失败: {e}"))?;
                            imports.push(format!("{}::{}", imp.module, imp.name));
                        }
                    }
                }
                _ => {}
            }
        }

        Ok(WasmModuleSummary {
            exports,
            imports,
            byte_len: wasm_bytes.len(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_minimal_wasm_and_rejects_corrupt_bytes() {
        let rt = WasmExtensionRuntime::new().unwrap();
        let summary = rt.inspect_module(b"\0asm\x01\0\0\0").unwrap();
        assert_eq!(summary.byte_len, 8);
        assert!(summary.exports.is_empty());
        assert!(summary.imports.is_empty());

        assert!(rt.inspect_module(b"not-a-wasm").is_err());
    }
}
