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
    encoder: wgpu::CommandEncoder,
    source: &wgpu::Buffer,
    offset: u64,
    len: usize,
) -> Vec<T> {
    let bytes = read_ranges(gpu, encoder, &[(source, offset, len * size_of::<T>())]).await;
    values(&bytes[0])
}

/// The values of `T` of `bytes` (whole values).
pub(crate) fn values<T: bytemuck::Pod>(bytes: &[u8]) -> Vec<T> {
    let len = bytes.len() / size_of::<T>();
    let mut out = vec![T::zeroed(); len];
    bytemuck::cast_slice_mut::<T, u8>(&mut out).copy_from_slice(&bytes[..len * size_of::<T>()]);
    out
}

/// The byte ranges `(source, offset, bytes)` (multiples of 4), after the commands of `encoder`
/// ran: copied into one staging buffer, mapped once (into more where one would be larger than the
/// device allows).
pub(crate) async fn read_ranges(
    gpu: &Gpu,
    mut encoder: wgpu::CommandEncoder,
    ranges: &[(&wgpu::Buffer, u64, usize)],
) -> Vec<Vec<u8>> {
    let size: u64 = ranges.iter().map(|r| r.2 as u64).sum();
    if ranges.len() > 1 && size > gpu.device.limits().max_buffer_size {
        // more than one staging buffer holds: in halves (each range fits, as its buffer does)
        let half = ranges.len() / 2;
        let mut out = Box::pin(read_ranges(gpu, encoder, &ranges[..half])).await;
        let encoder = gpu.device.create_command_encoder(&Default::default());
        out.extend(Box::pin(read_ranges(gpu, encoder, &ranges[half..])).await);
        return out;
    }
    let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("kernels readback"),
        size: size.max(4),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut at = 0;
    for &(source, offset, bytes) in ranges {
        if bytes > 0 {
            encoder.copy_buffer_to_buffer(source, offset, &staging, at, bytes as u64);
        }
        at += bytes as u64;
    }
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
    let mut out = Vec::with_capacity(ranges.len());
    {
        let data = staging
            .slice(..)
            .get_mapped_range()
            .expect("the mapped range is readable");
        let mut at = 0;
        for &(_, _, bytes) in ranges {
            out.push(data[at..at + bytes].to_vec());
            at += bytes;
        }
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
