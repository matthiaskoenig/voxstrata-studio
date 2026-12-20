//! Reading a buffer back from the GPU, as a future: natively the device is polled until the
//! copy is mapped, on the web the browser maps it while the future waits.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use voxstrata_render::Gpu;

/// The state of a mapping: its result once the callback ran, and who waits for it.
#[derive(Default)]
struct Shared {
    done: Option<Result<(), wgpu::BufferAsyncError>>,
    waker: Option<Waker>,
}

/// The future of a mapping.
struct Mapped(Arc<Mutex<Shared>>);

impl Future for Mapped {
    type Output = Result<(), wgpu::BufferAsyncError>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut s = self.0.lock().expect("the mapping's state is not poisoned");
        match s.done.take() {
            Some(done) => Poll::Ready(done),
            None => {
                s.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

/// `len` values of `T` of `source` from byte `offset`, after the commands of `encoder` ran.
pub(crate) async fn read_at<T: bytemuck::Pod>(
    gpu: &Gpu,
    mut encoder: wgpu::CommandEncoder,
    source: &wgpu::Buffer,
    offset: u64,
    len: usize,
) -> Vec<T> {
    let size = (len * size_of::<T>()) as u64;
    let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("kernels readback"),
        size: size.max(4),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    encoder.copy_buffer_to_buffer(source, offset, &staging, 0, size);
    gpu.queue.submit([encoder.finish()]);
    let shared = Arc::new(Mutex::new(Shared::default()));
    let callback = shared.clone();
    staging.slice(..).map_async(wgpu::MapMode::Read, move |r| {
        let mut s = callback
            .lock()
            .expect("the mapping's state is not poisoned");
        s.done = Some(r);
        if let Some(w) = s.waker.take() {
            w.wake();
        }
    });
    #[cfg(not(target_arch = "wasm32"))]
    gpu.device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        })
        .expect("the GPU finishes the kernel");
    Mapped(shared).await.expect("the readback maps");
    let mut out = vec![T::zeroed(); len];
    {
        let data = staging
            .slice(..)
            .get_mapped_range()
            .expect("the mapped range is readable");
        bytemuck::cast_slice_mut::<T, u8>(&mut out).copy_from_slice(&data[..size as usize]);
    }
    staging.unmap();
    out
}

/// The first `len` values of `T` of `source`, after the commands of `encoder` ran.
pub(crate) async fn read<T: bytemuck::Pod>(
    gpu: &Gpu,
    encoder: wgpu::CommandEncoder,
    source: &wgpu::Buffer,
    len: usize,
) -> Vec<T> {
    read_at(gpu, encoder, source, 0, len).await
}
