use anyhow::{Context, Result};
use polkavm::{
    BackendKind, Config, Engine, Linker, MemoryAccessError, Module, ModuleConfig, ProgramBlob,
    ProgramCounter, SandboxKind,
};
use std::{env, fs, path::Path};

fn main() -> Result<()> {
    let mut args_iter = env::args().skip(1);
    let mut list_exports = false;
    let mut path_arg = None;
    let mut export = "entry".to_string();

    let mut backend_flag: Option<BackendKind> = None;

    while let Some(arg) = args_iter.next() {
        match arg.as_str() {
            "--list-exports" | "-l" => {
                list_exports = true;
            }
            "--export" | "-e" => {
                export = args_iter
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("expected export after {arg}"))?;
            }
            "--backend" | "-b" => {
                let value = args_iter
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("expected backend after {arg}"))?;
                backend_flag = parse_backend(&value)?;
            }
            _ => {
                if path_arg.is_none() {
                    path_arg = Some(arg);
                } else {
                    return Err(anyhow::anyhow!("unexpected argument: {}", arg));
                }
            }
        }
    }

    let path_arg = path_arg.ok_or_else(|| {
        anyhow::anyhow!(
            "usage: polkavm-runner [--list-exports] <program.polkavm> [--export name]"
        )
    })?;
    let path = Path::new(&path_arg);

    run(path, export, list_exports, backend_flag)
}

fn run(
    path: &Path,
    export: String,
    list_exports: bool,
    backend_flag: Option<BackendKind>,
) -> Result<()> {
    let data = fs::read(path).with_context(|| format!("failed to read {}", path.display()))?;
    let blob = ProgramBlob::parse(data.into()).context("failed to parse polkavm blob")?;

    let mut config = Config::new();
    if let Some(backend) = backend_flag {
        config.set_backend(Some(backend));
        // The compiler backend requires a sandbox; prefer Linux when available.
        if backend == BackendKind::Compiler {
            config.set_sandbox(Some(SandboxKind::Linux));
        }
    }
    let engine = Engine::new(&config).context("failed to create engine")?;
    println!("selected backend: {}", engine.backend());
    let module = Module::from_blob(&engine, &ModuleConfig::new(), blob).context("failed to load module")?;
    let exports: Vec<_> = module.exports().collect();

    if list_exports {
        println!("exports:");
        for export in &exports {
            println!(
                "  {} @ {}",
                String::from_utf8_lossy(export.symbol().as_bytes()),
                export.program_counter()
            );
        }
        return Ok(());
    }

    let entry_pc = pick_entry_point(&exports, &export)?;

    if let Some(BackendKind::Compiler) = backend_flag {
        if engine.backend() != BackendKind::Compiler {
            eprintln!(
                "warning: compiler backend requested but not available; running with {}",
                engine.backend()
            );
        }
    }

    let linker: Linker<(), MemoryAccessError> = Linker::new();
    let instance_pre = linker.instantiate_pre(&module).context("failed to pre-instantiate module")?;
    let mut instance = instance_pre.instantiate().context("failed to instantiate module")?;

    let result: u64 = instance
        .call_typed_and_get_result(&mut (), entry_pc, ())
        .map_err(|e| anyhow::anyhow!("failed to invoke export: {:?}", e))?;

    println!("{result}");
    Ok(())
}

fn pick_entry_point(
    exports: &[polkavm::program::ProgramExport<&[u8]>],
    requested: &str,
) -> Result<ProgramCounter> {
    if let Some(pc) = exports
        .iter()
        .find(|e| e.symbol().as_bytes() == requested.as_bytes())
        .map(|e| e.program_counter())
    {
        return Ok(pc);
    }

    if let Ok(idx) = requested.parse::<usize>() {
        if let Some(export) = exports.get(idx) {
            return Ok(export.program_counter());
        }
    }

    if requested == "entry" && exports.len() == 1 {
        return Ok(exports[0].program_counter());
    }

    let names: Vec<String> = exports
        .iter()
        .map(|e| String::from_utf8_lossy(e.symbol().as_bytes()).to_string())
        .collect();
    Err(anyhow::anyhow!(
        "export not found: '{}'. Available exports: {:?}",
        requested,
        names
    ))
}

fn parse_backend(value: &str) -> Result<Option<BackendKind>> {
    match value {
        "auto" => Ok(None),
        "compiler" => Ok(Some(BackendKind::Compiler)),
        "interpreter" => Ok(Some(BackendKind::Interpreter)),
        other => Err(anyhow::anyhow!(
            "invalid backend: {other} (supported: auto, compiler, interpreter)"
        )),
    }
}
