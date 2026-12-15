use std::time::Instant;
use windows::{Win32::{Foundation::*, Graphics::{Direct3D::{*, Fxc::*}, Direct3D12::*, Dxgi::*, Dxgi::Common::*}, System::Threading::*}, core::{Interface, PCSTR, s}};
struct Dev { d: ID3D12Device, q: ID3D12CommandQueue, f: ID3D12Fence, al: ID3D12CommandAllocator, l: ID3D12GraphicsCommandList, n: std::cell::Cell<u64>, ev: HANDLE }
fn hp(t: D3D12_HEAP_TYPE) -> D3D12_HEAP_PROPERTIES { D3D12_HEAP_PROPERTIES { Type: t, CreationNodeMask: 1, VisibleNodeMask: 1, ..Default::default() } }
fn bufd(w: u64, f: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC { D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_BUFFER, Width: w, Height: 1, DepthOrArraySize: 1, MipLevels: 1, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR, Flags: f, ..Default::default() } }
impl Dev { unsafe fn new(a: &IDXGIAdapter1, t: D3D12_COMMAND_LIST_TYPE) -> Dev { unsafe {
    let mut d: Option<ID3D12Device> = None; D3D12CreateDevice(a, D3D_FEATURE_LEVEL_12_0, &mut d).unwrap(); Self::with(d.unwrap(), t) } }
  unsafe fn with(d: ID3D12Device, t: D3D12_COMMAND_LIST_TYPE) -> Dev { unsafe {
    let q = d.CreateCommandQueue(&D3D12_COMMAND_QUEUE_DESC { Type: t, ..Default::default() }).unwrap();
    let al: ID3D12CommandAllocator = d.CreateCommandAllocator(t).unwrap();
    let l: ID3D12GraphicsCommandList = d.CreateCommandList(0, t, &al, None).unwrap(); l.Close().unwrap();
    Dev { f: d.CreateFence(0, D3D12_FENCE_FLAG_NONE).unwrap(), q, al, l, n: 0.into(), ev: CreateEventW(None, false, false, None).unwrap(), d } } }
  unsafe fn buf(&self, w: u64, t: D3D12_HEAP_TYPE, s: D3D12_RESOURCE_STATES) -> ID3D12Resource { unsafe { let mut r: Option<ID3D12Resource> = None; self.d.CreateCommittedResource(&hp(t), D3D12_HEAP_FLAG_NONE, &bufd(w, D3D12_RESOURCE_FLAG_NONE), s, None, &mut r).unwrap(); r.unwrap() } }
  unsafe fn copy(&self, to: &ID3D12Resource, from: &ID3D12Resource, w: u64) { unsafe { self.start(to, from, w); self.wait() } }
  unsafe fn start(&self, to: &ID3D12Resource, from: &ID3D12Resource, w: u64) { unsafe {
    self.al.Reset().unwrap(); self.l.Reset(&self.al, None).unwrap(); self.l.CopyBufferRegion(to, 0, from, 0, w); self.l.Close().unwrap();
    self.q.ExecuteCommandLists(&[Some(self.l.cast().unwrap())]); self.n.set(self.n.get() + 1); self.q.Signal(&self.f, self.n.get()).unwrap(); } }
  unsafe fn wait(&self) { unsafe { if self.f.GetCompletedValue() < self.n.get() { self.f.SetEventOnCompletion(self.n.get(), self.ev).unwrap(); WaitForSingleObject(self.ev, 5000); } self.d.GetDeviceRemovedReason().unwrap(); } }
}

const N: u64 = 64 << 20;
const W: u64 = 1024;
const HLSL: &str = "RWByteAddressBuffer o : register(u0); cbuffer c : register(b0) { uint seed; }
[numthreads(64,1,1)] void cs(uint3 i : SV_DispatchThreadID, uint3 g : SV_GroupID) { uint n = i.x + i.y * 65536 ; o.Store(n * 4, (n * 2654435761u) ^ seed); }
float4 vs(uint v : SV_VertexID) : SV_Position { return float4(v == 1 ? 3 : -1, v == 2 ? 3 : -1, 0, 1); }
uint ps(float4 p : SV_Position) : SV_Target { uint n = uint(p.x) + uint(p.y) * 1024; return (n * 2654435761u) ^ seed; }";
unsafe fn sh(e: PCSTR, t: PCSTR) -> ID3DBlob { unsafe { let (mut b, mut m) = (None, None); if D3DCompile(HLSL.as_ptr().cast(), HLSL.len(), None, None, None, e, t, 0, 0, &mut b, Some(&mut m)).is_err() { panic!("{}", String::from_utf8_lossy(std::slice::from_raw_parts(m.clone().unwrap().GetBufferPointer().cast(), m.unwrap().GetBufferSize()))) } b.unwrap() } }
fn code(b: &ID3DBlob) -> D3D12_SHADER_BYTECODE { unsafe { D3D12_SHADER_BYTECODE { pShaderBytecode: b.GetBufferPointer(), BytecodeLength: b.GetBufferSize() } } }
fn bar(r: &ID3D12Resource, a: D3D12_RESOURCE_STATES, b: D3D12_RESOURCE_STATES) -> D3D12_RESOURCE_BARRIER { D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_TRANSITION, Flags: D3D12_RESOURCE_BARRIER_FLAG_NONE, Anonymous: D3D12_RESOURCE_BARRIER_0 { Transition: std::mem::ManuallyDrop::new(D3D12_RESOURCE_TRANSITION_BARRIER { pResource: unsafe { std::mem::transmute_copy(r) }, Subresource: 0, StateBefore: a, StateAfter: b }) } } }
fn main() { unsafe {
    let fac: IDXGIFactory4 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)).unwrap(); let ad = fac.EnumAdapters1(0).unwrap();
    let g = Dev::new(&ad, D3D12_COMMAND_LIST_TYPE_DIRECT); let d = &g.d;
    let ps = [D3D12_ROOT_PARAMETER { ParameterType: D3D12_ROOT_PARAMETER_TYPE_UAV, ..Default::default() }, D3D12_ROOT_PARAMETER { ParameterType: D3D12_ROOT_PARAMETER_TYPE_32BIT_CONSTANTS, Anonymous: D3D12_ROOT_PARAMETER_0 { Constants: D3D12_ROOT_CONSTANTS { Num32BitValues: 1, ..Default::default() } }, ..Default::default() }];
    let mut b = None; D3D12SerializeRootSignature(&D3D12_ROOT_SIGNATURE_DESC { NumParameters: 2, pParameters: ps.as_ptr(), ..Default::default() }, D3D_ROOT_SIGNATURE_VERSION_1, &mut b, None).unwrap(); let b = b.unwrap();
    let root: ID3D12RootSignature = d.CreateRootSignature(0, std::slice::from_raw_parts(b.GetBufferPointer().cast(), b.GetBufferSize())).unwrap();
    let (c, v, p) = (sh(s!("cs"), s!("cs_5_1")), sh(s!("vs"), s!("vs_5_1")), sh(s!("ps"), s!("ps_5_1")));
    let cp: ID3D12PipelineState = d.CreateComputePipelineState(&D3D12_COMPUTE_PIPELINE_STATE_DESC { pRootSignature: std::mem::transmute_copy(&root), CS: code(&c), ..Default::default() }).unwrap();
    let mut gd = D3D12_GRAPHICS_PIPELINE_STATE_DESC { pRootSignature: std::mem::transmute_copy(&root), VS: code(&v), PS: code(&p), SampleMask: !0, PrimitiveTopologyType: D3D12_PRIMITIVE_TOPOLOGY_TYPE_TRIANGLE, NumRenderTargets: 1, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, ..Default::default() };
    gd.RTVFormats[0] = DXGI_FORMAT_R32_UINT; gd.RasterizerState.FillMode = D3D12_FILL_MODE_SOLID; gd.RasterizerState.CullMode = D3D12_CULL_MODE_NONE; gd.BlendState.RenderTarget[0].RenderTargetWriteMask = 15;
    let gp: ID3D12PipelineState = d.CreateGraphicsPipelineState(&gd).unwrap();
    let mut vram: Option<ID3D12Resource> = None; d.CreateCommittedResource(&hp(D3D12_HEAP_TYPE_DEFAULT), D3D12_HEAP_FLAG_NONE, &bufd(N, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS), D3D12_RESOURCE_STATE_COMMON, None, &mut vram).unwrap(); let vram = vram.unwrap();
    let td = D3D12_RESOURCE_DESC { Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D, Width: W, Height: W as u32, DepthOrArraySize: 1, MipLevels: 1, Format: DXGI_FORMAT_R32_UINT, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Flags: D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET, ..Default::default() };
    let mut tex: Option<ID3D12Resource> = None; d.CreateCommittedResource(&hp(D3D12_HEAP_TYPE_DEFAULT), D3D12_HEAP_FLAG_NONE, &td, D3D12_RESOURCE_STATE_RENDER_TARGET, None, &mut tex).unwrap(); let tex = tex.unwrap();
    let h: ID3D12DescriptorHeap = d.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC { Type: D3D12_DESCRIPTOR_HEAP_TYPE_RTV, NumDescriptors: 1, ..Default::default() }).unwrap(); let rtv = h.GetCPUDescriptorHandleForHeapStart(); d.CreateRenderTargetView(&tex, None, rtv);
    let rb = g.buf(N + W * W * 4, D3D12_HEAP_TYPE_READBACK, D3D12_RESOURCE_STATE_COPY_DEST); let mut at = std::ptr::null_mut(); rb.Map(0, None, Some(&mut at)).unwrap(); let at: *mut u32 = at.cast();
    let words = (N + W * W * 4) as usize / 4; let secs: f64 = std::env::args().nth(1).map_or(3.0, |a| a.parse().unwrap());
    let t = Instant::now(); let (mut rounds, mut wrong, mut wrongd) = (0u32, 0u32, 0u32);
    while t.elapsed().as_secs_f64() < secs { let seed = rounds.wrapping_mul(7919) + 1;
        std::ptr::write_bytes(at, 0xAA, words);
        g.al.Reset().unwrap(); g.l.Reset(&g.al, None).unwrap(); let l = &g.l;
        l.SetComputeRootSignature(&root); l.SetPipelineState(&cp); l.SetComputeRootUnorderedAccessView(0, vram.GetGPUVirtualAddress()); l.SetComputeRoot32BitConstant(1, seed, 0);
        for _ in 0..8 { l.Dispatch(1024, 256, 1); l.ResourceBarrier(&[D3D12_RESOURCE_BARRIER { Type: D3D12_RESOURCE_BARRIER_TYPE_UAV, ..Default::default() }]); }
        l.SetGraphicsRootSignature(&root); l.SetPipelineState(&gp); l.SetGraphicsRootUnorderedAccessView(0, vram.GetGPUVirtualAddress()); l.SetGraphicsRoot32BitConstant(1, seed, 0); l.OMSetRenderTargets(1, Some(&rtv), false, None); l.RSSetViewports(&[D3D12_VIEWPORT { Width: W as f32, Height: W as f32, MaxDepth: 1.0, ..Default::default() }]); l.RSSetScissorRects(&[RECT { right: W as i32, bottom: W as i32, ..Default::default() }]); l.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST); l.DrawInstanced(3, 1, 0, 0);
        l.ResourceBarrier(&[bar(&tex, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE), bar(&vram, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
        l.CopyBufferRegion(&rb, 0, &vram, 0, N);
        let to = D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(&rb), Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT { Offset: N, Footprint: D3D12_SUBRESOURCE_FOOTPRINT { Format: DXGI_FORMAT_R32_UINT, Width: W as u32, Height: W as u32, Depth: 1, RowPitch: W as u32 * 4 } } } };
        l.CopyTextureRegion(&to, 0, 0, 0, &D3D12_TEXTURE_COPY_LOCATION { pResource: std::mem::transmute_copy(&tex), Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX, ..Default::default() }, None);
        l.ResourceBarrier(&[bar(&tex, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET)]); l.Close().unwrap();
        g.q.ExecuteCommandLists(&[Some(l.cast().unwrap())]); g.n.set(g.n.get() + 1); g.q.Signal(&g.f, g.n.get()).unwrap(); g.wait();
        let want = |i: usize| (i as u32).wrapping_mul(2654435761) ^ seed; let k = N as usize / 4;
        wrong += (0..k).step_by(37).any(|i| at.add(i).read() != want(i)) as u32; wrongd += (0..(W * W) as usize).any(|i| at.add(k + i).read() != want(i)) as u32; rounds += 1; }
    println!("{rounds} rounds, compute wrong in {wrong}, drawing wrong in {wrongd}");
} }
