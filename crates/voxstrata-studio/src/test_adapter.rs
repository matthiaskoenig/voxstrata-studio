//! The adapter the tests of the window draw on: the window egui_kittest builds and the worker
//! beside it ([`crate::host::InProcess`]) open their devices on the one [`pick`] gives, so that
//! their pictures compare pixel for pixel, and so that a run of the tests on a named adapter
//! draws the window on it too.
//!
//! `WGPU_ADAPTER_NAME` names the adapter, as it does for the renderer's own tests
//! (`voxstrata_render::Gpu::headless`): the first whose name holds it, whatever the case, and
//! with an empty name the first there is (the system's own GPU). Without the variable the tests
//! draw where egui_kittest draws: on a software rasterizer where there is one (the snapshots are
//! made on lavapipe), else on a discrete GPU before any other.

use std::sync::Arc;

use voxstrata_render::Gpu;

/// What [`choose`] goes by of an adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    /// Its name.
    pub name: String,
    /// What kind of device it is.
    pub kind: wgpu::DeviceType,
    /// The API it is reached through.
    pub backend: wgpu::Backend,
}

impl Candidate {
    /// The candidate `adapter` is.
    pub fn of(adapter: &wgpu::Adapter) -> Candidate {
        let info = adapter.get_info();
        Candidate {
            name: info.name,
            kind: info.device_type,
            backend: info.backend,
        }
    }
}

/// The index of the adapter the tests draw on among `adapters`, in the order wgpu lists them.
/// `name` is the value of `WGPU_ADAPTER_NAME` (none: not set). An adapter of the browser is
/// never chosen: the tests read their pictures back at once.
pub fn choose(adapters: &[Candidate], name: Option<&str>) -> Result<usize, String> {
    let native = || {
        adapters
            .iter()
            .enumerate()
            .filter(|(_, a)| a.backend != wgpu::Backend::BrowserWebGpu)
    };
    match name {
        Some(name) => {
            let wanted = name.to_lowercase();
            native()
                .find(|(_, a)| a.name.to_lowercase().contains(&wanted))
                .map(|(i, _)| i)
                .ok_or_else(|| {
                    format!(
                        "WGPU_ADAPTER_NAME names {name:?}, and no adapter is called so: {:?}",
                        adapters.iter().map(|a| a.name.as_str()).collect::<Vec<_>>()
                    )
                })
        }
        // egui_kittest's order: a software rasterizer, then a discrete GPU, then by the API
        None => native()
            .min_by_key(|(_, a)| {
                let kind = match a.kind {
                    wgpu::DeviceType::Cpu => 0,
                    wgpu::DeviceType::DiscreteGpu => 1,
                    _ => 2,
                };
                let backend = match a.backend {
                    wgpu::Backend::Metal => 0,
                    wgpu::Backend::Vulkan => 1,
                    wgpu::Backend::Dx12 => 2,
                    wgpu::Backend::Gl => 4,
                    _ => 7,
                };
                (kind, backend)
            })
            .map(|(i, _)| i)
            .ok_or_else(|| "no adapter to draw the tests on".to_owned()),
    }
}

/// The adapter the tests draw on among `adapters` ([`choose`], by `WGPU_ADAPTER_NAME`).
pub fn pick(adapters: &[wgpu::Adapter]) -> Result<wgpu::Adapter, String> {
    let candidates: Vec<Candidate> = adapters.iter().map(Candidate::of).collect();
    let name = std::env::var("WGPU_ADAPTER_NAME").ok();
    choose(&candidates, name.as_deref()).map(|i| adapters[i].clone())
}

/// The setup of a window of the tests: `Harness::builder().wgpu_setup(test_adapter::wgpu_setup())`
/// draws it on the adapter [`pick`] gives.
pub fn wgpu_setup() -> egui_wgpu::WgpuSetup {
    let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    setup
        .instance_descriptor
        .backends
        .remove(wgpu::Backends::BROWSER_WEBGPU);
    setup.native_adapter_selector = Some(Arc::new(|adapters, _surface| pick(adapters)));
    egui_wgpu::WgpuSetup::CreateNew(setup)
}

/// The adapter the tests draw on, of an instance of its own.
fn adapter() -> wgpu::Adapter {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::all()));
    pick(&adapters).unwrap_or_else(|e| panic!("{e}"))
}

/// A device of its own on the adapter the tests draw on (the worker's, beside a window's).
pub fn gpu() -> Gpu {
    pollster::block_on(Gpu::open(&adapter())).expect("a device on the tests' adapter")
}

/// The adapter the tests draw on, if it is not a software rasterizer: its name. The snapshots
/// are made on a software rasterizer (lavapipe) and compared only there; on a GPU a test still
/// draws its pictures and asserts everything else.
pub fn hardware() -> Option<&'static str> {
    static HARDWARE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    HARDWARE
        .get_or_init(|| {
            let info = adapter().get_info();
            (info.device_type != wgpu::DeviceType::Cpu).then_some(info.name)
        })
        .as_deref()
}

#[cfg(test)]
mod tests {
    use super::{Candidate, choose};

    fn candidate(name: &str, kind: wgpu::DeviceType, backend: wgpu::Backend) -> Candidate {
        Candidate {
            name: name.to_owned(),
            kind,
            backend,
        }
    }

    /// What a Linux desktop lists: its GPU first, lavapipe, and both again through OpenGL.
    fn desktop() -> Vec<Candidate> {
        use wgpu::{Backend, DeviceType};
        vec![
            candidate(
                "Intel(R) UHD Graphics 770 (ADL-S GT1)",
                DeviceType::IntegratedGpu,
                Backend::Vulkan,
            ),
            candidate(
                "llvmpipe (LLVM 20.1.2, 256 bits)",
                DeviceType::Cpu,
                Backend::Vulkan,
            ),
            candidate(
                "Mesa Intel(R) UHD Graphics 770 (ADL-S GT1)",
                DeviceType::IntegratedGpu,
                Backend::Gl,
            ),
        ]
    }

    #[test]
    fn the_adapter_named_is_chosen_whatever_the_case() {
        assert_eq!(choose(&desktop(), Some("llvmpipe")), Ok(1));
        assert_eq!(choose(&desktop(), Some("intel")), Ok(0));
        assert_eq!(choose(&desktop(), Some("INTEL")), Ok(0));
    }

    #[test]
    fn an_empty_name_chooses_the_first_adapter() {
        assert_eq!(choose(&desktop(), Some("")), Ok(0));
    }

    #[test]
    fn a_name_no_adapter_has_is_refused_with_the_names_there_are() {
        let refused = choose(&desktop(), Some("radeon")).expect_err("no such adapter");
        assert!(
            refused.contains("radeon") && refused.contains("llvmpipe"),
            "{refused}"
        );
    }

    #[test]
    fn without_a_name_a_software_rasterizer_is_chosen_then_a_discrete_gpu() {
        use wgpu::{Backend, DeviceType};
        assert_eq!(choose(&desktop(), None), Ok(1));
        let gpus = vec![
            candidate("integrated", DeviceType::IntegratedGpu, Backend::Vulkan),
            candidate("discrete, GL", DeviceType::DiscreteGpu, Backend::Gl),
            candidate("discrete", DeviceType::DiscreteGpu, Backend::Vulkan),
        ];
        assert_eq!(choose(&gpus, None), Ok(2));
        assert_eq!(choose(&gpus[..1], None), Ok(0));
    }

    #[test]
    fn an_adapter_of_the_browser_is_never_chosen() {
        use wgpu::{Backend, DeviceType};
        let adapters = vec![
            candidate("browser", DeviceType::Other, Backend::BrowserWebGpu),
            candidate("llvmpipe", DeviceType::Cpu, Backend::Vulkan),
        ];
        assert_eq!(choose(&adapters, Some("")), Ok(1));
        assert_eq!(choose(&adapters, None), Ok(1));
        assert!(choose(&adapters[..1], None).is_err());
    }
}
