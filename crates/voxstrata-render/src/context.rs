//! The GPU a renderer runs on: device, queue and what the adapter can do.

/// What a host is told of an error of a device which no error scope caught (on the web: a
/// shader module or a pipeline WebGPU refused), as text.
pub type GpuErrorHook = fn(String);

static GPU_ERROR_HOOK: std::sync::OnceLock<GpuErrorHook> = std::sync::OnceLock::new();

/// Tell `hook` the errors of the devices made from now on ([`Gpu::from_device`]) which no error
/// scope caught, in place of wgpu's handler (which panics). The first hook set stays.
pub fn set_gpu_error_hook(hook: GpuErrorHook) {
    let _ = GPU_ERROR_HOOK.set(hook);
}

/// What kind of adapter renders: it chooses the default budgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdapterClass {
    /// A discrete GPU with its own memory.
    Discrete,
    /// A GPU sharing the system memory (laptops, Alder Lake iGPU, Apple silicon).
    Integrated,
    /// A software rasterizer (lavapipe, SwiftShader, WARP).
    Software,
    /// Anything else (a virtual GPU, an unknown type, the browser).
    Other,
}

/// The capabilities of an adapter that change what the renderer does.
#[derive(Debug, Clone)]
pub struct Caps {
    /// The adapter class.
    pub class: AdapterClass,
    /// The adapter's name, for logs and the memory panel.
    pub adapter_name: String,
    /// The backend (Vulkan, Metal, DX12, WebGPU, GL).
    pub backend: wgpu::Backend,
    /// The limits the device was created with.
    pub limits: wgpu::Limits,
    /// Float32 textures can be sampled with linear filtering.
    pub float32_filterable: bool,
    /// GPU timestamps can be queried.
    pub timestamps: bool,
    /// `f16` is available in shaders.
    pub shader_f16: bool,
    /// Vertex shaders can read storage buffers (FEM surfaces need it). From the adapter's
    /// downlevel flags ([`Caps::with_downlevel`]); without them, every backend but GL is taken
    /// to have it.
    pub vertex_storage: bool,
}

impl Caps {
    /// The capabilities from an adapter's description, limits and features.
    pub fn new(info: &wgpu::AdapterInfo, limits: &wgpu::Limits, features: wgpu::Features) -> Caps {
        let name = info.name.to_lowercase();
        let software_name = ["llvmpipe", "lavapipe", "swiftshader", "warp", "software"]
            .iter()
            .any(|s| name.contains(s));
        let class = match info.device_type {
            _ if software_name => AdapterClass::Software,
            wgpu::DeviceType::DiscreteGpu => AdapterClass::Discrete,
            wgpu::DeviceType::IntegratedGpu => AdapterClass::Integrated,
            wgpu::DeviceType::Cpu => AdapterClass::Software,
            _ => AdapterClass::Other,
        };
        Caps {
            class,
            adapter_name: info.name.clone(),
            backend: info.backend,
            limits: limits.clone(),
            float32_filterable: features.contains(wgpu::Features::FLOAT32_FILTERABLE),
            timestamps: features.contains(wgpu::Features::TIMESTAMP_QUERY),
            shader_f16: features.contains(wgpu::Features::SHADER_F16),
            vertex_storage: info.backend != wgpu::Backend::Gl,
        }
    }

    /// These capabilities with what the adapter's downlevel `flags` say.
    pub fn with_downlevel(mut self, flags: wgpu::DownlevelFlags) -> Caps {
        self.vertex_storage = flags.contains(wgpu::DownlevelFlags::VERTEX_STORAGE);
        self
    }

    /// The features the renderer uses when the adapter has them.
    pub fn wanted_features(available: wgpu::Features) -> wgpu::Features {
        available
            & (wgpu::Features::FLOAT32_FILTERABLE
                | wgpu::Features::TIMESTAMP_QUERY
                | wgpu::Features::SHADER_F16)
    }

    /// The adapter is a software rasterizer.
    pub fn is_software(&self) -> bool {
        self.class == AdapterClass::Software
    }
}

/// A GPU could not be opened.
#[derive(Debug, thiserror::Error)]
pub enum GpuError {
    /// No adapter.
    #[error("no GPU adapter: {0}")]
    Adapter(#[from] wgpu::RequestAdapterError),
    /// The adapter refused the device.
    #[error("the GPU refused the device: {0}")]
    Device(#[from] wgpu::RequestDeviceError),
}

/// A device and queue with the capabilities they were opened with.
#[derive(Debug, Clone)]
pub struct Gpu {
    /// The device.
    pub device: wgpu::Device,
    /// Its queue.
    pub queue: wgpu::Queue,
    /// What it can do.
    pub caps: Caps,
}

impl Gpu {
    /// The device a host should request from `adapter` for the renderer: the adapter's limits and
    /// the optional features the renderer uses where present.
    pub fn device_descriptor(adapter: &wgpu::Adapter) -> wgpu::DeviceDescriptor<'static> {
        wgpu::DeviceDescriptor {
            label: Some("voxstrata-render"),
            required_features: Caps::wanted_features(adapter.features()),
            required_limits: adapter.limits(),
            ..Default::default()
        }
    }

    /// The renderer on a device the host created (from [`Gpu::device_descriptor`]), shared with
    /// the host's UI. A host which has the adapter gives its downlevel flags with
    /// [`Gpu::with_downlevel`].
    pub fn from_device(info: &wgpu::AdapterInfo, device: wgpu::Device, queue: wgpu::Queue) -> Gpu {
        let caps = Caps::new(info, &device.limits(), device.features());
        if let Some(&hook) = GPU_ERROR_HOOK.get() {
            device.on_uncaptured_error(std::sync::Arc::new(move |e| hook(e.to_string())));
        }
        Gpu {
            device,
            queue,
            caps,
        }
    }

    /// This GPU with what its adapter's downlevel `flags` say ([`Caps::with_downlevel`]).
    pub fn with_downlevel(mut self, flags: wgpu::DownlevelFlags) -> Gpu {
        self.caps = self.caps.with_downlevel(flags);
        self
    }

    /// A GPU without a window (tests, headless rendering, the CLI).
    pub async fn headless() -> Result<Gpu, GpuError> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = wgpu::util::initialize_adapter_from_env_or_default(&instance, None).await?;
        Gpu::open(&adapter).await
    }

    /// Open a device on `adapter` with every limit it has and the features the renderer uses.
    pub async fn open(adapter: &wgpu::Adapter) -> Result<Gpu, GpuError> {
        let features = Caps::wanted_features(adapter.features());
        let limits = adapter.limits();
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("voxstrata-render"),
                required_features: features,
                required_limits: limits.clone(),
                ..Default::default()
            })
            .await?;
        let caps = Caps::new(&adapter.get_info(), &limits, features)
            .with_downlevel(adapter.get_downlevel_capabilities().flags);
        Ok(Gpu {
            device,
            queue,
            caps,
        })
    }
}
