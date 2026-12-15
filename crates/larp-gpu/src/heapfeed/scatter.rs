//! The fed heap's parcels ([`super::parcel`]) on a compute queue of their
//! own (`LARP_HEAP_SCATTER`, tic-1c91): a dispatch writes each to its places
//! in the card buffer. The large announcements stay copies on the copy
//! queue, which moves big blocks faster. The host queues go behind both
//! ([`behind`], `Host::behind_copies`). Between the two queues only writes of
//! the same bytes need an order: [`Order`] finds them and has one queue wait
//! for the other.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use windows::Win32::Graphics::Direct3D12::*;
use windows::core::Interface;

use super::Queued;
use super::parcel::{Parcel, join, meets};
use crate::host::Host;

/// Ranges of the card buffer written on one of the two queues that may not
/// have run yet, each send's sorted and apart, by the value signalled on that
/// queue's fence behind it.
struct Order(Vec<(u64, Vec<(u64, u64)>)>);

impl Order {
    /// Forgets the sends up to `done`.
    fn finished(&mut self, done: u64) {
        self.0.retain(|s| s.0 > done);
    }

    /// The last of these sends that writes a byte of `ranges`, which the
    /// other queue's next send has to wait for. It and those before it are
    /// forgotten: whatever goes there from here on is behind them.
    fn behind(&mut self, ranges: &[(u64, u64)]) -> Option<u64> {
        let last = self
            .0
            .iter()
            .filter(|(_, sent)| {
                let (few, many) = if sent.len() < ranges.len() { (&sent[..], ranges) } else { (ranges, &sent[..]) };
                few.iter().any(|r| meets(many, r.0, r.1))
            })
            .map(|s| s.0)
            .max()?;
        self.finished(last);
        Some(last)
    }
}

struct Scatter {
    queue: ID3D12CommandQueue,
    fence: ID3D12Fence,
    root: ID3D12RootSignature,
    pipeline: ID3D12PipelineState,
    /// Lists sent, by the value of `fence` behind them.
    lists: Mutex<Vec<(u64, ID3D12CommandAllocator, ID3D12GraphicsCommandList7)>>,
    /// The last value signalled on `fence` (under the submission lock).
    sent: AtomicU64,
    /// Per host queue, the value it was told to wait for last, or found
    /// reached.
    waited: Mutex<[u64; 2]>,
    /// The parcels' ranges and the copies' (under the submission lock).
    order: Mutex<(Order, Order)>,
}

/// Since the last [`line`]: waits of this queue for the copy queue, and of
/// the copy queue for this one.
static WAITS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

static SCATTER: OnceLock<Option<Scatter>> = OnceLock::new();
static READY: AtomicBool = AtomicBool::new(false);

/// Whether the heap's writes go this way.
pub(super) fn ready() -> bool {
    READY.load(Ordering::Acquire)
}

/// The card buffer, of `len` bytes, is made and nothing was sent to it yet.
pub(super) fn begin(len: u64) {
    if !crate::perf_flags::heap_scatter() || len > super::parcel::HEAP_MOST {
        return;
    }
    let made = SCATTER.get_or_init(|| {
        let host = crate::host::host()?;
        Scatter::new(&host.device)
            .inspect_err(|e| tracing::warn!("the fed graphics heap's writes stay on the copy queue: {e}"))
            .ok()
    });
    READY.store(made.is_some(), Ordering::Release);
}

impl Scatter {
    fn new(device: &ID3D12Device) -> Result<Scatter, String> {
        let view = |kind, register| D3D12_ROOT_PARAMETER {
            ParameterType: kind,
            Anonymous: D3D12_ROOT_PARAMETER_0 {
                Descriptor: D3D12_ROOT_DESCRIPTOR { ShaderRegister: register, RegisterSpace: 0 },
            },
            ShaderVisibility: D3D12_SHADER_VISIBILITY_ALL,
        };
        let params = [
            crate::host::root_param_constants(0, 1),
            view(D3D12_ROOT_PARAMETER_TYPE_SRV, 0),
            view(D3D12_ROOT_PARAMETER_TYPE_SRV, 1),
            view(D3D12_ROOT_PARAMETER_TYPE_UAV, 0),
        ];
        let desc = D3D12_ROOT_SIGNATURE_DESC {
            NumParameters: params.len() as u32,
            pParameters: params.as_ptr(),
            ..Default::default()
        };
        let source = include_str!("scatter.hlsl");
        let code = crate::host::compile(source, windows::core::s!("main"), windows::core::s!("cs_5_1"))
            .map_err(|e| format!("the shader did not compile ({e})"))?;
        // SAFETY: plain creation; the descriptions point at live parameters
        // and code, and the blob's bytes are used before it is dropped.
        let made = unsafe {
            (|| -> windows::core::Result<_> {
                let mut blob = None;
                D3D12SerializeRootSignature(&desc, D3D_ROOT_SIGNATURE_VERSION_1, &mut blob, None)?;
                let blob: windows::Win32::Graphics::Direct3D::ID3DBlob =
                    blob.ok_or(windows::Win32::Foundation::E_FAIL)?;
                let bytes = std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize());
                let root: ID3D12RootSignature = device.CreateRootSignature(0, bytes)?;
                let pipeline: ID3D12PipelineState =
                    device.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC {
                        pRootSignature: std::mem::transmute_copy(&root),
                        CS: D3D12_SHADER_BYTECODE { pShaderBytecode: code.as_ptr().cast(), BytecodeLength: code.len() },
                        ..Default::default()
                    })?;
                let queue: ID3D12CommandQueue = device.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC {
                    Type: D3D12_COMMAND_LIST_TYPE_COMPUTE,
                    ..Default::default()
                })?;
                let fence: ID3D12Fence = device.CreateFence(0, D3D12_FENCE_FLAG_NONE)?;
                Ok(Scatter {
                    queue,
                    fence,
                    root,
                    pipeline,
                    lists: Mutex::new(Vec::new()),
                    sent: AtomicU64::new(0),
                    waited: Mutex::new([0; 2]),
                    order: Mutex::new((Order(Vec::new()), Order(Vec::new()))),
                })
            })()
        }
        .map_err(|e| format!("its objects could not be made ({e})"))?;
        // (Its barriers need these lists.)
        made.list(device).map(|l| made.keep(0, l)).map_err(|e| format!("no list for it ({e})"))?;
        Ok(made)
    }

    /// An open list: one that has run, or a new one.
    fn list(&self, device: &ID3D12Device) -> windows::core::Result<(ID3D12CommandAllocator, ID3D12GraphicsCommandList7)> {
        // SAFETY: plain queries and creation; a list that has run is reset.
        unsafe {
            let done = self.fence.GetCompletedValue();
            let kept = {
                let mut lists = self.lists.lock().unwrap_or_else(|e| e.into_inner());
                lists.iter().position(|l| l.0 <= done).map(|i| lists.swap_remove(i))
            };
            if let Some((_, allocator, list)) = kept {
                // (Closed already, or still open from [`Scatter::new`].)
                let _ = list.Close();
                allocator.Reset()?;
                list.Reset(&allocator, None)?;
                return Ok((allocator, list));
            }
            let allocator: ID3D12CommandAllocator = device.CreateCommandAllocator(D3D12_COMMAND_LIST_TYPE_COMPUTE)?;
            let list: ID3D12GraphicsCommandList =
                device.CreateCommandList(0, D3D12_COMMAND_LIST_TYPE_COMPUTE, &allocator, None)?;
            Ok((allocator, list.cast()?))
        }
    }

    fn keep(&self, value: u64, (allocator, list): (ID3D12CommandAllocator, ID3D12GraphicsCommandList7)) {
        self.lists.lock().unwrap_or_else(|e| e.into_inner()).push((value, allocator, list));
    }

    /// Sends `parcel` to the card buffer `to`; the value signalled behind it.
    fn send(&self, host: &Host, to: &ID3D12Resource, parcel: &Parcel) -> windows::core::Result<u64> {
        let (allocator, list) = self.list(&host.device)?;
        // Behind the parcels before this one.
        let barrier = D3D12_GLOBAL_BARRIER {
            SyncBefore: D3D12_BARRIER_SYNC_ALL,
            SyncAfter: D3D12_BARRIER_SYNC_ALL,
            AccessBefore: D3D12_BARRIER_ACCESS_COMMON,
            AccessAfter: D3D12_BARRIER_ACCESS_COMMON,
        };
        // SAFETY: an open list of ours; live buffers, which the caller keeps
        // until the submission has finished, behind this queue.
        unsafe {
            list.Barrier(&[D3D12_BARRIER_GROUP {
                Type: D3D12_BARRIER_TYPE_GLOBAL,
                NumBarriers: 1,
                Anonymous: D3D12_BARRIER_GROUP_0 { pGlobalBarriers: &barrier },
            }]);
            let from = parcel.buffer.GetGPUVirtualAddress();
            list.SetComputeRootSignature(&self.root);
            list.SetPipelineState(&self.pipeline);
            list.SetComputeRoot32BitConstant(0, parcel.jobs, 0);
            list.SetComputeRootShaderResourceView(1, from + parcel.offset);
            list.SetComputeRootShaderResourceView(2, from + parcel.data);
            list.SetComputeRootUnorderedAccessView(3, to.GetGPUVirtualAddress());
            list.Dispatch(parcel.jobs.div_ceil(64), 1, 1);
            list.Close()?;
            self.queue.ExecuteCommandLists(&[Some(list.cast()?)]);
            let value = self.sent.load(Ordering::Relaxed) + 1;
            self.queue.Signal(&self.fence, value)?;
            self.sent.store(value, Ordering::Release);
            self.keep(value, (allocator, list));
            Ok(value)
        }
    }
}

/// Sends `parcel` to the card buffer `to`, beside `copies`, which the caller
/// sends on the copy queue right after and which write none of its bytes.
/// Under the submission lock.
pub(super) fn send(host: &Host, to: &ID3D12Resource, copies: &[Queued], parcel: Option<&mut Parcel>) {
    let Some(Some(s)) = SCATTER.get() else { return };
    let sent = crate::submitzones::host(|| -> windows::core::Result<()> {
        let mut order = s.order.lock().unwrap_or_else(|e| e.into_inner());
        let (parcels, copied) = &mut *order;
        // SAFETY: plain queries; queues and fences of ours, at values whose
        // signals are on their queues.
        unsafe {
            parcels.finished(s.fence.GetCompletedValue());
            copied.finished(host.copies_done());
            let mut ranges: Vec<(u64, u64)> = copies.iter().map(|q| (q.at, q.at + q.len)).collect();
            join(&mut ranges);
            let before = parcels.behind(&ranges);
            if let Some(parcel) = parcel {
                if let Some(value) = copied.behind(&parcel.ranges) {
                    s.queue.Wait(host.copies_fence(value), value)?;
                    WAITS[0].fetch_add(1, Ordering::Relaxed);
                }
                let value = s.send(host, to, parcel)?;
                parcels.0.push((value, std::mem::take(&mut parcel.ranges)));
            }
            if let Some(value) = before {
                host.copies_behind(&s.fence, value)?;
                WAITS[1].fetch_add(1, Ordering::Relaxed);
            }
            if !ranges.is_empty() {
                copied.0.push((host.copies_next(), ranges));
            }
        }
        Ok(())
    });
    if let Err(e) = sent {
        crate::host::fail(format_args!("the fed graphics heap's writes could not be sent ({e})"));
    }
}

/// Behind `super::line`.
pub(super) fn line(frames: f64) {
    let [parcels, copies] = WAITS.each_ref().map(|w| w.swap(0, Ordering::Relaxed) as f64 / frames);
    if ready() {
        tracing::info!(
            "the fed graphics heap's two queues, per frame: parcels behind copies of the same bytes {parcels:.2}, copies \
             behind parcels {copies:.2}"
        );
    }
}

/// Host queue `queue`, which is `on`, runs nothing sent to it from here on
/// before every write sent here so far (as `Host::behind_copies`).
pub(crate) fn behind(queue: usize, on: &ID3D12CommandQueue) {
    let Some(Some(s)) = SCATTER.get() else { return };
    let value = s.sent.load(Ordering::Acquire);
    let mut waited = s.waited.lock().unwrap_or_else(|e| e.into_inner());
    if value <= waited[queue] {
        return;
    }
    waited[queue] = value;
    // SAFETY: a plain query; a queue and a fence of ours, at a value whose
    // signal is on its queue.
    unsafe {
        if s.fence.GetCompletedValue() >= value {
            return;
        }
        if let Err(e) = on.Wait(&s.fence, value) {
            crate::host::fail(format_args!("a host queue could not be told to wait for the heap's writes ({e})"));
        }
    }
    crate::cardzones::behind(queue, crate::cardzones::WAIT_COPY);
}

/// Returns once every write sent here so far has run (checks).
#[cfg(feature = "diagnostics")]
pub(super) fn finish() {
    if let Some(Some(s)) = SCATTER.get() {
        // SAFETY: a fence of ours; no event: the call waits.
        let _ = unsafe { s.fence.SetEventOnCompletion(s.sent.load(Ordering::Acquire), Default::default()) };
    }
}

#[cfg(test)]
mod tests {
    use super::Order;

    #[test]
    fn a_queue_waits_for_the_last_send_of_the_other_that_writes_the_same_bytes() {
        let sends = || Order(vec![(3, vec![(0, 16), (64, 80)]), (4, vec![(32, 48)]), (5, vec![(128, 256)])]);
        assert_eq!(sends().behind(&[(16, 32), (48, 64), (80, 128)]), None);
        assert_eq!(sends().behind(&[]), None);
        let mut order = sends();
        assert_eq!(order.behind(&[(8, 12), (40, 44)]), Some(4));
        // Those up to it are waited for; the later one is not.
        assert_eq!(order.behind(&[(0, 100)]), None);
        assert_eq!(order.behind(&[(0, 100), (255, 300)]), Some(5));
        let mut order = sends();
        order.finished(3);
        assert_eq!(order.behind(&[(0, 16)]), None);
    }
}
