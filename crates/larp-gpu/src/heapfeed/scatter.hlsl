// Writes a parcel of the fed heap to its places (parcel.rs, scatter.rs).
// A job: the heap's dword, with the dwords to move less one in the top six
// bits; the byte of the data they come from.
ByteAddressBuffer jobs : register(t0);
ByteAddressBuffer data : register(t1);
RWByteAddressBuffer heap : register(u0);
cbuffer Constants : register(b0) { uint count; }

[numthreads(64, 1, 1)]
void main(uint id : SV_DispatchThreadID) {
    if (id >= count) return;
    const uint2 job = jobs.Load2(id * 8);
    uint to = (job.x & 0x03ffffff) * 4;
    uint from = job.y;
    uint left = (job.x >> 26) + 1;
    for (; left >= 4; left -= 4, to += 16, from += 16) heap.Store4(to, data.Load4(from));
    for (; left > 0; left--, to += 4, from += 4) heap.Store(to, data.Load(from));
}
