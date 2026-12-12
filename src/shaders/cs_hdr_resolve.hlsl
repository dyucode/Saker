// Saker 1.1a Stage 2: Per-Frame Dynamic HDR Peak Luminance Resolver (`cs_5_0`)
// Inspired by Aleksoid1978 MPC Video Renderer 0.11.1 (`cs_hdr_resolve`).
// Computes 99.8th-percentile frame peak nits with automatic scene-cut detection (`0` CPU readbacks!).

ByteAddressBuffer hist_buf : register(t0);
RWStructuredBuffer<float4> hdr_state : register(u0);

cbuffer ResolveCB : register(b0) {
    float smoothing_alpha; // Exponential smoothing factor (e.g. 0.08)
    float scene_cut_pq;    // Mean PQ delta threshold triggering 1-frame snap (e.g. 0.12)
    float peak_floor_nits; // Minimum peak floor so dark scenes stay cinematic (e.g. 250.0)
    float peak_percentile; // Tail percentile ignoring isolated hot pixels (e.g. 0.998)
};

// Exact SMPTE ST.2084 (PQ) EOTF: PQ [0..1] -> Linear Luminance [0..10000 nits]
float pq_to_nits(float pq) {
    const float m1 = 0.1593017578125;
    const float m2 = 78.84375;
    const float c1 = 0.8359375;
    const float c2 = 18.8515625;
    const float c3 = 18.6875;
    float p = pow(max(pq, 0.0), 1.0 / m2);
    float num = max(p - c1, 0.0);
    float den = max(c2 - c3 * p, 1e-6);
    return pow(num / den, 1.0 / m1) * 10000.0;
}

[numthreads(1, 1, 1)]
void main() {
    uint total = 0u;
    float weighted_sum = 0.0;
    [loop]
    for (uint i = 0u; i < 128u; ++i) {
        uint c = hist_buf.Load(i * 4u);
        total += c;
        weighted_sum += (float)c * ((float)i / 127.0);
    }

    if (total == 0u) {
        return;
    }

    float avg_pq = weighted_sum / (float)total;
    uint target_rank = max(1u, (uint)((float)total * peak_percentile));
    uint accum = 0u;
    uint peak_bin = 127u;
    for (uint b = 0u; b < 128u; ++b) {
        accum += hist_buf.Load(b * 4u);
        if (accum >= target_rank) {
            peak_bin = b;
            break;
        }
    }

    float peak_pq = (float)peak_bin / 127.0;
    float measured_nits = clamp(pq_to_nits(peak_pq), peak_floor_nits, 10000.0);

    float4 prev = hdr_state[0];
    float prev_smoothed = prev.y;
    float prev_avg_pq = prev.z;
    float initialized = prev.w;

    float smoothed_nits;
    if (initialized < 0.5 || abs(avg_pq - prev_avg_pq) > scene_cut_pq) {
        // Scene cut or first frame: snap immediately to prevent brightness pumping!
        smoothed_nits = measured_nits;
    } else {
        smoothed_nits = lerp(prev_smoothed, measured_nits, smoothing_alpha);
    }

    hdr_state[0] = float4(measured_nits, smoothed_nits, avg_pq, 1.0);
}
